//! Turn 边界幂等 `McpContextDelta`：统一产出 `Fact::ExtensionFact { namespace: "context.delta", ext_type: "mcp" }`。

use crate::hub::{McpHub, McpPhase};
use serde::{Deserialize, Serialize};
use xylitol_sdk::Fact;

/// 单台 Server `instructions` 硬截断上限（Unicode 字符）。
pub const MAX_SERVER_INSTRUCTIONS_CHARS: usize = 1_500;

/// 单次 `McpContextDelta` 全部 `instructions` 累计硬截断上限（Unicode 字符）。
pub const MAX_TOTAL_INSTRUCTIONS_CHARS: usize = 4_096;

/// `Fact::ExtensionFact` 标准命名空间与类型名（与 `xylitol-providers::EpochProjector` 对齐）。
pub const CONTEXT_DELTA_NAMESPACE: &str = "context.delta";
pub const MCP_CONTEXT_DELTA_EXT_TYPE: &str = "mcp";

/// 单工具索引短提示（不塞完整 JSON Schema，保持 Delta 紧凑且稳定）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolIndexHint {
    pub name: String,
    pub summary: String,
}

/// 单台 MCP Server 的增量摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerDelta {
    pub server_id: String,
    pub phase: McpPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_excerpt: Option<String>,
    #[serde(default)]
    pub instructions_truncated: bool,
    #[serde(default)]
    pub tool_index: Vec<ToolIndexHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_hint: Option<String>,
    pub has_resources: bool,
    pub has_prompts: bool,
}

/// Turn 边界幂等上下文增量载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpContextDelta {
    pub revision: u64,
    pub content_hash: String,
    pub servers: Vec<McpServerDelta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentioned_unready: Vec<String>,
}

impl McpContextDelta {
    /// 转换为标准 `Fact::ExtensionFact { namespace: "context.delta", ext_type: "mcp" }`。
    pub fn to_extension_fact(&self) -> Fact {
        Fact::ExtensionFact {
            namespace: CONTEXT_DELTA_NAMESPACE.into(),
            ext_type: MCP_CONTEXT_DELTA_EXT_TYPE.into(),
            critical: false,
            cas_refs: vec![],
            data: serde_json::to_value(self).expect("McpContextDelta serializable"),
        }
    }
}

/// 面向 Turn 边界（非 `Running` 态 steer）的纯方法：计算是否需要注入 `McpContextDelta`。
pub fn compute_next_context_delta(
    hub: &McpHub,
    last_injected_rev: u64,
    last_injected_hash: Option<&str>,
    user_input: &str,
) -> Option<McpContextDelta> {
    if hub.is_empty() {
        return None;
    }

    let rev = hub.revision();
    let snapshots = hub.server_snapshots();

    let mut remaining_chars = MAX_TOTAL_INSTRUCTIONS_CHARS;
    let mut servers = Vec::with_capacity(snapshots.len());
    let mut mentioned_unready = Vec::new();
    let input_lower = user_input.to_ascii_lowercase();

    for snap in snapshots {
        let is_unready = matches!(
            snap.phase,
            McpPhase::Connecting | McpPhase::NeedsAuth | McpPhase::Failed
        );
        if is_unready {
            let sid_lower = snap.server_id.to_ascii_lowercase();
            let explicit_tag = format!("@mcp:{sid_lower}");
            let explicit_quoted = format!("@mcp:\"{sid_lower}");
            if input_lower.contains(&explicit_tag)
                || input_lower.contains(&explicit_quoted)
                || contains_word(&input_lower, &sid_lower)
            {
                mentioned_unready.push(snap.server_id.clone());
            }
        }

        let (instructions_excerpt, instructions_truncated) = if snap.phase == McpPhase::Ready {
            match snap.instructions.as_deref() {
                Some(raw) if remaining_chars > 0 => {
                    let budget = remaining_chars.min(MAX_SERVER_INSTRUCTIONS_CHARS);
                    let (excerpt, truncated) = truncate_chars(raw, budget);
                    remaining_chars = remaining_chars.saturating_sub(excerpt.chars().count());
                    (Some(excerpt), truncated)
                }
                Some(_) => (None, true),
                None => (None, false),
            }
        } else {
            (None, false)
        };

        let policy_hint = match snap.phase {
            McpPhase::NeedsAuth => Some(format!("run `xylitol mcp auth {}`", snap.server_id)),
            McpPhase::Connecting => Some("server connecting in background".into()),
            McpPhase::Failed => snap.last_error.clone(),
            _ => None,
        };

        let tool_index = if snap.phase == McpPhase::Ready {
            snap.tools
                .iter()
                .map(|t| ToolIndexHint {
                    name: t.name.clone(),
                    summary: truncate_chars(&t.description, 120).0,
                })
                .collect()
        } else {
            vec![]
        };

        servers.push(McpServerDelta {
            server_id: snap.server_id,
            phase: snap.phase,
            instructions_excerpt,
            instructions_truncated,
            tool_index,
            policy_hint,
            has_resources: snap.server_caps.has_resources,
            has_prompts: snap.server_caps.has_prompts,
        });
    }

    let hash_input = serde_json::json!({
        "servers": &servers,
        "mentioned_unready": &mentioned_unready,
    });
    let canonical = serde_json::to_vec(&hash_input).expect("delta hash input serializable");
    let content_hash = blake3::hash(&canonical).to_hex().to_string();

    let is_first_turn = last_injected_rev == 0;
    let rev_and_content_changed =
        rev > last_injected_rev && last_injected_hash != Some(content_hash.as_str());
    let has_mentioned_unready = !mentioned_unready.is_empty();

    if !is_first_turn && !rev_and_content_changed && !has_mentioned_unready {
        return None;
    }

    Some(McpContextDelta {
        revision: rev,
        content_hash,
        servers,
        mentioned_unready,
    })
}

fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    let mut out = String::new();
    for (count, ch) in text.chars().enumerate() {
        if count >= max_chars {
            return (out, true);
        }
        out.push(ch);
    }
    (out, false)
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .any(|tok| tok == needle)
}

impl McpHub {
    /// 纯方法：在 Turn 边界（非 steer）计算幂等 `McpContextDelta`。
    pub fn next_context_delta(
        &self,
        last_injected_rev: u64,
        last_injected_hash: Option<&str>,
        user_input: &str,
    ) -> Option<McpContextDelta> {
        compute_next_context_delta(self, last_injected_rev, last_injected_hash, user_input)
    }
}
