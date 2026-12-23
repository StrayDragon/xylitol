//! 确定性紧凑 `.d.ts` 生成：字典序、描述截断、枚举截断与深度折叠。

use crate::assembly::McpBridgeToolSpec;
use std::collections::{BTreeMap, BTreeSet};
use xylitol_sdk::ToolDescriptor;

/// 静态 `.d.ts` 总字节预算。
pub const DTS_STATIC_BUDGET_BYTES: usize = 4 * 1024;
/// 单条工具描述单行字符上限。
pub const DTS_DESCRIPTION_MAX_CHARS: usize = 80;
/// 枚举值展示上限，超出即截断。
pub const DTS_ENUM_MAX_ITEMS: usize = 8;
/// 嵌套类型深度上限，超出折叠为 `Record<string, unknown>`。
pub const DTS_MAX_NESTING_DEPTH: usize = 4;
/// 默认不把动态 MCP 工具内联进 `run_code.description`。
pub const DEFAULT_INLINE_MCP_DTS_MAX_TOOLS: usize = 0;

/// 生成非 MCP 工具的静态 `.d.ts`，末尾固定追加通用 `mcp` 三方法签名。
pub fn generate_tools_dts(tools: &[ToolDescriptor]) -> String {
    let mcp_block = generic_mcp_block();
    let mut sorted: Vec<&ToolDescriptor> = tools
        .iter()
        .filter(|tool| tool.wire_name != "run_code")
        .collect();
    sorted.sort_by(|a, b| {
        a.wire_name
            .cmp(&b.wire_name)
            .then_with(|| a.plugin_id.cmp(&b.plugin_id))
            .then_with(|| a.version.cmp(&b.version))
            .then_with(|| a.schema_digest.cmp(&b.schema_digest))
    });
    let mut seen = BTreeSet::new();
    let mut lines = Vec::new();
    for tool in sorted {
        if !seen.insert(tool.wire_name.clone()) {
            continue;
        }
        let args_type = schema_to_ts(&tool.json_schema, 0);
        let description = single_line_description(&tool.description);
        let comment = if description.is_empty() {
            String::new()
        } else {
            format!(" // {description}")
        };
        lines.push(format!(
            "  {}(args: {args_type}): Promise<unknown>;{comment}",
            property_name(&tool.wire_name)
        ));
    }

    let footer = "};\n";
    let budget = DTS_STATIC_BUDGET_BYTES.saturating_sub(mcp_block.len());
    let mut out = String::from("declare const tools: {\n");
    let mut included = 0usize;
    for line in &lines {
        if out.len() + line.len() + 1 + footer.len() > budget {
            break;
        }
        out.push_str(line);
        out.push('\n');
        included += 1;
    }
    if included < lines.len() {
        let omitted = lines.len() - included;
        let marker = format!("  // ... {omitted} more tool(s) omitted\n");
        if out.len() + marker.len() + footer.len() <= budget {
            out.push_str(&marker);
        }
    }
    if out.len() + footer.len() <= budget {
        out.push_str(footer);
    } else {
        truncate_to_char_boundary(&mut out, budget.saturating_sub(footer.len()));
        out.push_str(footer);
    }
    out.push_str(&mcp_block);
    out
}

/// 生成动态 MCP 工具的紧凑 `.d.ts`，按 `(server_id, tool_name)` 字典序确定。
pub fn generate_mcp_dts(tools: &[McpBridgeToolSpec]) -> String {
    let mut sorted: Vec<&McpBridgeToolSpec> = tools.iter().collect();
    sorted.sort_by(|a, b| {
        a.server_id
            .cmp(&b.server_id)
            .then_with(|| a.tool_name.cmp(&b.tool_name))
            .then_with(|| a.description.cmp(&b.description))
    });
    let mut grouped: BTreeMap<&str, Vec<&McpBridgeToolSpec>> = BTreeMap::new();
    for spec in sorted {
        grouped
            .entry(spec.server_id.as_str())
            .or_default()
            .push(spec);
    }
    let mut out = String::from("declare const mcp: {\n");
    let footer = "};\n";
    for (server_id, specs) in grouped {
        let server_line = format!("  {}: {{\n", property_name(server_id));
        if out.len() + server_line.len() + footer.len() > DTS_STATIC_BUDGET_BYTES {
            break;
        }
        out.push_str(&server_line);
        for spec in specs {
            let args_type = schema_to_ts(&spec.input_schema, 0);
            let description = single_line_description(&spec.description);
            let comment = if description.is_empty() {
                String::new()
            } else {
                format!(" // {description}")
            };
            let line = format!(
                "    {}(args: {args_type}): Promise<unknown>;{comment}\n",
                property_name(&spec.tool_name)
            );
            if out.len() + line.len() + 4 + footer.len() > DTS_STATIC_BUDGET_BYTES {
                break;
            }
            out.push_str(&line);
        }
        if out.len() + 4 + footer.len() <= DTS_STATIC_BUDGET_BYTES {
            out.push_str("  };\n");
        }
    }
    if out.len() + footer.len() <= DTS_STATIC_BUDGET_BYTES {
        out.push_str(footer);
    } else {
        truncate_to_char_boundary(
            &mut out,
            DTS_STATIC_BUDGET_BYTES.saturating_sub(footer.len()),
        );
        out.push_str(footer);
    }
    out
}

fn truncate_to_char_boundary(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// 作为 `run_code.description` 的静态层文本（不包含动态 MCP 工具）。
pub fn generate_run_code_description(static_tools: &[ToolDescriptor]) -> String {
    let dts = generate_tools_dts(static_tools);
    format!("在受限 JS 沙箱内编排当前 [[Thread]] 可见工具与 MCP 调用。\n\n{dts}")
}

/// 固定三行通用 MCP 方法签名。
pub fn generic_mcp_block() -> String {
    let mut out = String::from("declare const mcp: {\n");
    out.push_str("  list(): Promise<{ servers: unknown[]; tools: unknown[] }>;\n");
    out.push_str("  describe(server: string): Promise<string>;\n");
    out.push_str(
        "  call(server: string, tool: string, arguments?: Record<string, unknown>): Promise<unknown>;\n",
    );
    out.push_str("};\n");
    out
}

fn single_line_description(description: &str) -> String {
    let collapsed = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = collapsed.chars().count();
    if count <= DTS_DESCRIPTION_MAX_CHARS {
        return collapsed;
    }
    let mut out: String = collapsed
        .chars()
        .take(DTS_DESCRIPTION_MAX_CHARS - 1)
        .collect();
    out.push('…');
    out
}

fn property_name(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        serde_json::to_string(name).unwrap_or_else(|_| "\"?\"".into())
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
}

fn schema_to_ts(schema: &serde_json::Value, depth: usize) -> String {
    if depth > DTS_MAX_NESTING_DEPTH {
        return "Record<string, unknown>".into();
    }
    let Some(object) = schema.as_object() else {
        return "unknown".into();
    };
    if let Some(values) = object.get("enum").and_then(serde_json::Value::as_array)
        && !values.is_empty()
    {
        if values.len() <= DTS_ENUM_MAX_ITEMS {
            return values
                .iter()
                .map(json_literal_type)
                .collect::<Vec<_>>()
                .join(" | ");
        }
        let shown = values
            .iter()
            .take(DTS_ENUM_MAX_ITEMS)
            .map(json_literal_type)
            .collect::<Vec<_>>()
            .join(" | ");
        let base = if values.iter().all(serde_json::Value::is_string) {
            "string"
        } else if values.iter().all(serde_json::Value::is_number) {
            "number"
        } else if values.iter().all(serde_json::Value::is_boolean) {
            "boolean"
        } else {
            "unknown"
        };
        return format!(
            "{shown} | {base} /* +{} more */",
            values.len() - DTS_ENUM_MAX_ITEMS
        );
    }
    if let Some(variants) = object
        .get("oneOf")
        .or_else(|| object.get("anyOf"))
        .and_then(serde_json::Value::as_array)
        && !variants.is_empty()
    {
        return variants
            .iter()
            .map(|variant| schema_to_ts(variant, depth))
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(variants) = object.get("allOf").and_then(serde_json::Value::as_array)
        && !variants.is_empty()
    {
        return variants
            .iter()
            .map(|variant| schema_to_ts(variant, depth))
            .collect::<Vec<_>>()
            .join(" & ");
    }
    match object.get("type").and_then(serde_json::Value::as_str) {
        Some("string") => "string".into(),
        Some("integer") | Some("number") => "number".into(),
        Some("boolean") => "boolean".into(),
        Some("null") => "null".into(),
        Some("array") => {
            let item = object
                .get("items")
                .map(|items| schema_to_ts(items, depth + 1))
                .unwrap_or_else(|| "unknown".into());
            if item.contains(' ') {
                format!("({item})[]")
            } else {
                format!("{item}[]")
            }
        }
        Some("object") | None => object_type(object, depth),
        Some(_) => "unknown".into(),
    }
}

fn object_type(object: &serde_json::Map<String, serde_json::Value>, depth: usize) -> String {
    let Some(properties) = object
        .get("properties")
        .and_then(serde_json::Value::as_object)
    else {
        return "Record<string, unknown>".into();
    };
    if properties.is_empty() {
        return "Record<string, unknown>".into();
    }
    let required: BTreeSet<&str> = object
        .get("required")
        .and_then(serde_json::Value::as_array)
        .map(|items| items.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let sorted: BTreeMap<&String, &serde_json::Value> = properties.iter().collect();
    let parts: Vec<String> = sorted
        .into_iter()
        .map(|(name, schema)| {
            let optional = if required.contains(name.as_str()) {
                ""
            } else {
                "?"
            };
            format!(
                "{}{optional}: {}",
                property_name(name),
                schema_to_ts(schema, depth + 1)
            )
        })
        .collect();
    format!("{{ {} }}", parts.join("; "))
}

fn json_literal_type(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => {
            serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
        }
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::Bool(flag) => flag.to_string(),
        serde_json::Value::Null => "null".into(),
        _ => "unknown".into(),
    }
}
