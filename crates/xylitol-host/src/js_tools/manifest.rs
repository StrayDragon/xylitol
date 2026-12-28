//! JS 工具包清单解析、校验与确定性摘要计算。

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fmt;
use xylitol_providers::canonical_json_bytes;
use xylitol_sdk::SideEffectClass;

use crate::plugin_mount::ControlPlane;

/// 当前受支持的 JS 工具清单格式版本。
pub const JS_TOOL_SCHEMA_VERSION: u32 = 1;
/// 单个 JS 工具默认墙钟超时（毫秒）。
pub const DEFAULT_JS_TOOL_TIMEOUT_MS: u64 = 15_000;
/// 单个 JS 工具允许的最大墙钟超时（毫秒）。
pub const MAX_JS_TOOL_TIMEOUT_MS: u64 = 300_000;
/// 单个 JS 工具默认堆上限（MiB）。
pub const DEFAULT_JS_TOOL_HEAP_MB: u32 = 16;
/// 单个 JS 工具允许的最大堆上限（MiB）。
pub const MAX_JS_TOOL_HEAP_MB: u32 = 64;

/// JS 工具清单与包加载错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsToolError {
    InvalidManifest(String),
    Io(String),
    Serialization(String),
}

impl fmt::Display for JsToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidManifest(message) => write!(f, "invalid js tool manifest: {message}"),
            Self::Io(message) => write!(f, "js tool io error: {message}"),
            Self::Serialization(message) => write!(f, "js tool serialization error: {message}"),
        }
    }
}

impl std::error::Error for JsToolError {}

fn default_timeout_ms() -> u64 {
    DEFAULT_JS_TOOL_TIMEOUT_MS
}

fn default_heap_mb() -> u32 {
    DEFAULT_JS_TOOL_HEAP_MB
}

/// JS 工具资源上限。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsToolLimits {
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_heap_mb")]
    pub heap_mb: u32,
}

impl Default for JsToolLimits {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_JS_TOOL_TIMEOUT_MS,
            heap_mb: DEFAULT_JS_TOOL_HEAP_MB,
        }
    }
}

/// JS 工具包清单（`manifest.json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsToolManifest {
    pub schema_version: u32,
    pub plugin_id: String,
    pub wire_name: String,
    pub version: String,
    pub variant: String,
    pub description: String,
    pub json_schema: serde_json::Value,
    pub side_effect: SideEffectClass,
    /// 是否允许作为压缩分叉的临时只读工具；仅纯只读且无嵌套调用的 JS 工具可开启。
    #[serde(default)]
    pub ephemeral_read_only: bool,
    pub idempotent_hint: bool,
    pub control_plane: ControlPlane,
    #[serde(default)]
    pub limits: JsToolLimits,
}

impl JsToolManifest {
    /// 解析并校验清单 JSON。
    pub fn parse_str(raw: &str) -> Result<Self, JsToolError> {
        let manifest: Self = serde_json::from_str(raw)
            .map_err(|err| JsToolError::InvalidManifest(err.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// 校验字段完整性与资源上限边界。
    pub fn validate(&self) -> Result<(), JsToolError> {
        if self.schema_version != JS_TOOL_SCHEMA_VERSION {
            return Err(JsToolError::InvalidManifest(format!(
                "unsupported schema_version {}",
                self.schema_version
            )));
        }
        if self.plugin_id.trim().is_empty() {
            return Err(JsToolError::InvalidManifest(
                "plugin_id must not be empty".into(),
            ));
        }
        if self.wire_name.trim().is_empty()
            || self.wire_name.contains('@')
            || self.wire_name.contains('/')
        {
            return Err(JsToolError::InvalidManifest(format!(
                "invalid wire_name `{}`",
                self.wire_name
            )));
        }
        if self.version.trim().is_empty() {
            return Err(JsToolError::InvalidManifest(
                "version must not be empty".into(),
            ));
        }
        if self.variant.trim().is_empty() {
            return Err(JsToolError::InvalidManifest(
                "variant must not be empty".into(),
            ));
        }
        if self.description.trim().is_empty() {
            return Err(JsToolError::InvalidManifest(
                "description must not be empty".into(),
            ));
        }
        if !self.json_schema.is_object() {
            return Err(JsToolError::InvalidManifest(
                "json_schema must be a JSON object".into(),
            ));
        }
        if self.ephemeral_read_only && self.side_effect != SideEffectClass::ReadOnly {
            return Err(JsToolError::InvalidManifest(
                "ephemeral_read_only requires side_effect read_only".into(),
            ));
        }
        if self.limits.timeout_ms == 0 || self.limits.timeout_ms > MAX_JS_TOOL_TIMEOUT_MS {
            return Err(JsToolError::InvalidManifest(format!(
                "timeout_ms {} outside 1..={MAX_JS_TOOL_TIMEOUT_MS}",
                self.limits.timeout_ms
            )));
        }
        if self.limits.heap_mb == 0 || self.limits.heap_mb > MAX_JS_TOOL_HEAP_MB {
            return Err(JsToolError::InvalidManifest(format!(
                "heap_mb {} outside 1..={MAX_JS_TOOL_HEAP_MB}",
                self.limits.heap_mb
            )));
        }
        Ok(())
    }

    /// 计算钉入 `ToolDescriptor.schema_digest` 的确定性摘要。
    pub fn schema_digest(&self, entry_js: &str) -> String {
        let entry_js_blake3 = blake3::hash(entry_js.as_bytes()).to_hex().to_string();
        let payload = serde_json::json!({
            "description": self.description,
            "json_schema": self.json_schema,
            "side_effect": self.side_effect,
            "idempotent_hint": self.idempotent_hint,
            "entry_js_blake3": entry_js_blake3,
        });
        blake3::hash(&canonical_json_bytes(&payload))
            .to_hex()
            .to_string()
    }
}

/// 已校验的 JS 工具包（清单 + 入口脚本 + 摘要）。
#[derive(Debug, Clone)]
pub struct JsToolPackage {
    pub manifest: JsToolManifest,
    pub entry_js: String,
    pub entry_js_blake3: String,
    pub schema_digest: String,
    /// 仅由宿主内嵌可信包构造时开启的临时只读执行能力；外部目录加载的包始终为 false。
    ephemeral_read_only: bool,
}

impl JsToolPackage {
    /// 由清单与入口脚本构造包并校验入口非空。
    pub fn new(manifest: JsToolManifest, entry_js: impl Into<String>) -> Result<Self, JsToolError> {
        manifest.validate()?;
        let entry_js = entry_js.into();
        if entry_js.trim().is_empty() {
            return Err(JsToolError::InvalidManifest(
                "entry.js must not be empty".into(),
            ));
        }
        let entry_js_blake3 = blake3::hash(entry_js.as_bytes()).to_hex().to_string();
        let schema_digest = manifest.schema_digest(&entry_js);
        Ok(Self {
            manifest,
            entry_js,
            entry_js_blake3,
            schema_digest,
            ephemeral_read_only: false,
        })
    }

    pub(crate) fn with_trusted_ephemeral_read_only(mut self) -> Self {
        self.ephemeral_read_only = self.manifest.ephemeral_read_only;
        self
    }

    pub(crate) fn trusted_ephemeral_read_only(&self) -> bool {
        self.ephemeral_read_only
    }
}

/// 将桥接参数反序列化为原语请求类型并返回可读错误文本。
pub(crate) fn parse_json_argument<T: DeserializeOwned>(
    arguments: serde_json::Value,
) -> Result<T, String> {
    serde_json::from_value(arguments).map_err(|err| err.to_string())
}
