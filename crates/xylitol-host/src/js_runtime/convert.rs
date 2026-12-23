//! `serde_json::Value` 与 `quickjs-oxide` `Value` 的双向有界转换。

use super::SandboxError;
use quickjs_oxide::engine::api::core::{Js, JsString, ObjectRef, PropertyKey, RuntimeError, Value};
use std::fmt;

/// 转换围栏：最大嵌套深度与近似序列化字节预算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvertLimits {
    pub max_depth: usize,
    pub max_bytes: usize,
}

/// 转换失败的结构化原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConvertError {
    DepthExceeded { max_depth: usize },
    SerializedTooLarge { max_bytes: usize },
    CyclicValue,
    Unsupported(String),
    Engine(String),
    Interrupted,
    OutOfMemory,
}

impl fmt::Display for ConvertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DepthExceeded { max_depth } => {
                write!(f, "value nesting exceeds {max_depth} levels")
            }
            Self::SerializedTooLarge { max_bytes } => {
                write!(f, "serialized value exceeds {max_bytes} bytes")
            }
            Self::CyclicValue => f.write_str("value contains a reference cycle"),
            Self::Unsupported(detail) => write!(f, "unsupported value: {detail}"),
            Self::Engine(detail) => write!(f, "javascript engine error: {detail}"),
            Self::Interrupted => f.write_str("javascript execution interrupted"),
            Self::OutOfMemory => f.write_str("javascript heap limit exceeded"),
        }
    }
}

impl std::error::Error for ConvertError {}

impl ConvertError {
    pub fn to_sandbox_error(&self) -> SandboxError {
        let code = match self {
            Self::DepthExceeded { .. } => "JSON_DEPTH_EXCEEDED",
            Self::SerializedTooLarge { .. } => "RESULT_TOO_LARGE",
            Self::CyclicValue => "CYCLIC_VALUE",
            Self::Unsupported(_) => "UNSUPPORTED_VALUE",
            Self::Engine(_) => "SANDBOX_INTERNAL",
            Self::Interrupted => "INTERRUPTED",
            Self::OutOfMemory => "OUT_OF_MEMORY",
        };
        SandboxError::new(code, self.to_string())
    }
}

fn convert_js_error(error: RuntimeError) -> ConvertError {
    match error {
        RuntimeError::Interrupted => ConvertError::Interrupted,
        RuntimeError::OutOfMemory => ConvertError::OutOfMemory,
        other => ConvertError::Engine(other.to_string()),
    }
}

/// 将 JSON 值转换为 JS 值；受深度与字节预算约束。
pub fn json_to_js<J: Js>(
    js: &mut J,
    value: &serde_json::Value,
    limits: &ConvertLimits,
) -> Result<Value, ConvertError> {
    let mut used = 0usize;
    json_to_js_at(js, value, 0, limits, &mut used)
}

fn json_to_js_at<J: Js>(
    js: &mut J,
    value: &serde_json::Value,
    depth: usize,
    limits: &ConvertLimits,
    used: &mut usize,
) -> Result<Value, ConvertError> {
    if depth > limits.max_depth {
        return Err(ConvertError::DepthExceeded {
            max_depth: limits.max_depth,
        });
    }
    match value {
        serde_json::Value::Null => {
            charge(used, 4, limits)?;
            Ok(Value::Null)
        }
        serde_json::Value::Bool(flag) => {
            charge(used, 5, limits)?;
            Ok(Value::Bool(*flag))
        }
        serde_json::Value::Number(number) => {
            charge(used, 24, limits)?;
            if let Some(integer) = number.as_i64() {
                if i32::try_from(integer).is_ok() {
                    Ok(Value::Int(integer as i32))
                } else {
                    Ok(Value::number(integer as f64))
                }
            } else if let Some(unsigned) = number.as_u64() {
                Ok(Value::number(unsigned as f64))
            } else if let Some(float) = number.as_f64() {
                Ok(Value::number(float))
            } else {
                Err(ConvertError::Unsupported("non-finite number".into()))
            }
        }
        serde_json::Value::String(text) => {
            charge(used, text.len() + 2, limits)?;
            let js_string = JsString::try_from_utf8(text)
                .map_err(|error| convert_js_error(RuntimeError::from(error)))?;
            Ok(Value::String(js_string))
        }
        serde_json::Value::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(json_to_js_at(js, item, depth + 1, limits, used)?);
            }
            let object = js.new_array_from_values(values).map_err(convert_js_error)?;
            Ok(Value::Object(object))
        }
        serde_json::Value::Object(map) => {
            let object = js.new_object().map_err(convert_js_error)?;
            for (key, child) in map {
                charge(used, key.len() + 3, limits)?;
                let property_key = PropertyKey::from_js_string(
                    JsString::try_from_utf8(key)
                        .map_err(|error| convert_js_error(RuntimeError::from(error)))?,
                );
                let child = json_to_js_at(js, child, depth + 1, limits, used)?;
                js.set_property(&object, &property_key, child)
                    .map_err(convert_js_error)?;
            }
            Ok(Value::Object(object))
        }
    }
}

/// 将 JS 值转换为 JSON；检测引用环、函数/符号与大结果。
pub fn js_to_json<J: Js>(
    js: &mut J,
    value: &Value,
    limits: &ConvertLimits,
) -> Result<serde_json::Value, ConvertError> {
    let mut used = 0usize;
    let mut ancestors = Vec::new();
    let converted = js_to_json_at(js, value, 0, limits, &mut ancestors, &mut used)?;
    let serialized = serde_json::to_vec(&converted)
        .map_err(|error| ConvertError::Unsupported(error.to_string()))?;
    if serialized.len() > limits.max_bytes {
        return Err(ConvertError::SerializedTooLarge {
            max_bytes: limits.max_bytes,
        });
    }
    Ok(converted)
}

fn js_to_json_at<J: Js>(
    js: &mut J,
    value: &Value,
    depth: usize,
    limits: &ConvertLimits,
    ancestors: &mut Vec<ObjectRef>,
    used: &mut usize,
) -> Result<serde_json::Value, ConvertError> {
    if depth > limits.max_depth {
        return Err(ConvertError::DepthExceeded {
            max_depth: limits.max_depth,
        });
    }
    match value {
        Value::Undefined | Value::Null => {
            charge(used, 4, limits)?;
            Ok(serde_json::Value::Null)
        }
        Value::Bool(flag) => {
            charge(used, 5, limits)?;
            Ok(serde_json::Value::Bool(*flag))
        }
        Value::Int(integer) => {
            charge(used, 24, limits)?;
            Ok(serde_json::Value::from(*integer))
        }
        Value::Float(float) => {
            charge(used, 24, limits)?;
            Ok(serde_json::Number::from_f64(*float)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null))
        }
        Value::BigInt(_) => Err(ConvertError::Unsupported(
            "BigInt cannot be represented as JSON".into(),
        )),
        Value::Symbol(_) => Err(ConvertError::Unsupported(
            "Symbol cannot be represented as JSON".into(),
        )),
        Value::String(text) => {
            let text = text.to_utf8_lossy();
            charge(used, text.len() + 2, limits)?;
            Ok(serde_json::Value::String(text))
        }
        Value::Object(object) => {
            if ancestors.iter().any(|ancestor| ancestor == object) {
                return Err(ConvertError::CyclicValue);
            }
            if js.as_callable(object).map_err(convert_js_error)?.is_some() {
                charge(used, 4, limits)?;
                return Ok(serde_json::Value::Null);
            }
            ancestors.push(object.clone());
            let converted = if js.is_array_object(object).map_err(convert_js_error)? {
                charge(used, 2, limits)?;
                let length_key = PropertyKey::from_js_string(JsString::from_static("length"));
                let length_value = js
                    .get_property(object, &length_key)
                    .map_err(convert_js_error)?;
                let length = length_value
                    .as_number()
                    .filter(|number| number.is_finite() && *number >= 0.0)
                    .map(|number| number as usize)
                    .unwrap_or(0);
                if length > limits.max_bytes {
                    return Err(ConvertError::SerializedTooLarge {
                        max_bytes: limits.max_bytes,
                    });
                }
                let mut items = Vec::with_capacity(length.min(256));
                for index in 0..length {
                    let key = PropertyKey::index(u32::try_from(index).map_err(|_| {
                        ConvertError::SerializedTooLarge {
                            max_bytes: limits.max_bytes,
                        }
                    })?);
                    let item = js.get_property(object, &key).map_err(convert_js_error)?;
                    items.push(js_to_json_at(
                        js,
                        &item,
                        depth + 1,
                        limits,
                        ancestors,
                        used,
                    )?);
                }
                serde_json::Value::Array(items)
            } else {
                charge(used, 2, limits)?;
                let keys = js.own_property_keys(object).map_err(convert_js_error)?;
                let mut map = serde_json::Map::new();
                for key in keys {
                    let Some(key_text) = key.to_js_string() else {
                        charge(used, 1, limits)?;
                        continue;
                    };
                    let key_text = key_text.to_utf8_lossy();
                    let child = js.get_property(object, &key).map_err(convert_js_error)?;
                    if matches!(child, Value::Undefined) {
                        charge(used, 1, limits)?;
                        continue;
                    }
                    if let Value::Object(child_object) = &child
                        && js
                            .as_callable(child_object)
                            .map_err(convert_js_error)?
                            .is_some()
                    {
                        charge(used, 1, limits)?;
                        continue;
                    }
                    charge(used, key_text.len() + 3, limits)?;
                    map.insert(
                        key_text,
                        js_to_json_at(js, &child, depth + 1, limits, ancestors, used)?,
                    );
                }
                serde_json::Value::Object(map)
            };
            ancestors.pop();
            Ok(converted)
        }
    }
}

fn charge(used: &mut usize, bytes: usize, limits: &ConvertLimits) -> Result<(), ConvertError> {
    *used = used.saturating_add(bytes);
    if *used > limits.max_bytes {
        Err(ConvertError::SerializedTooLarge {
            max_bytes: limits.max_bytes,
        })
    } else {
        Ok(())
    }
}

/// 将 JS 异常/拒绝值转换为结构化沙箱错误。
pub fn sandbox_error_from_js<J: Js>(
    js: &mut J,
    value: &Value,
    limits: &ConvertLimits,
) -> SandboxError {
    if let Value::Object(object) = value {
        let is_error = js.is_error_object(object).unwrap_or(false);
        if is_error {
            let name = string_property(js, object, "name");
            let message =
                string_property(js, object, "message").unwrap_or_else(|| "javascript error".into());
            let stack = string_property(js, object, "stack");
            let code = classify_js_error(name.as_deref(), &message);
            return SandboxError {
                code: code.into(),
                message,
                name,
                stack,
                details: None,
            };
        }
        if let Ok(json) = js_to_json(js, value, limits) {
            let code = json
                .get("code")
                .and_then(|value| value.as_str())
                .unwrap_or("JS_EXCEPTION")
                .to_owned();
            let message = json
                .get("message")
                .and_then(|value| value.as_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| "javascript exception".into());
            let mut details = json;
            if let Some(map) = details.as_object_mut() {
                map.remove("code");
                map.remove("message");
            }
            let details = match details {
                serde_json::Value::Object(map) if map.is_empty() => None,
                other => Some(other),
            };
            return SandboxError {
                code,
                message,
                name: None,
                stack: None,
                details,
            };
        }
    }
    let message = js
        .to_js_string(value)
        .map(|text| text.to_utf8_lossy())
        .or_else(|_| js.print_value(value))
        .unwrap_or_else(|_| "javascript exception".into());
    SandboxError {
        code: "JS_EXCEPTION".into(),
        message,
        name: None,
        stack: None,
        details: None,
    }
}

fn string_property<J: Js>(js: &mut J, object: &ObjectRef, name: &'static str) -> Option<String> {
    let key = PropertyKey::from_js_string(JsString::from_static(name));
    let value = js.get_property(object, &key).ok()?;
    if value == Value::Undefined {
        return None;
    }
    js.to_js_string(&value)
        .ok()
        .map(|text| text.to_utf8_lossy())
}

fn classify_js_error(name: Option<&str>, message: &str) -> &'static str {
    match (name, message) {
        (Some("InternalError"), text) if text.contains("out of memory") => "OUT_OF_MEMORY",
        (Some("InternalError"), text) if text.contains("stack overflow") => "STACK_OVERFLOW",
        (Some("InternalError"), text) if text.contains("interrupted") => "INTERRUPTED",
        (Some("SyntaxError"), _) => "SYNTAX_ERROR",
        (Some("TypeError"), _) => "JS_TYPE_ERROR",
        (Some("ReferenceError"), _) => "JS_REFERENCE_ERROR",
        (Some("RangeError"), _) => "JS_RANGE_ERROR",
        _ => "JS_EXCEPTION",
    }
}
