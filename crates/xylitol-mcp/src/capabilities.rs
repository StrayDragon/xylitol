//! 代码即真源的 `MCP_CLIENT_CAPABILITIES` 实时能力矩阵与三层机械防漂移锁。
//!
//! 1. **编译期符号锚定**：`cap_entry!` 强制每条 `Supported`/`Partial` 记录绑定真实 Rust 符号路径。
//! 2. **握手能力单源派生**：`build_wire_client_capabilities` 仅由 `MCP_CLIENT_CAPABILITIES` 遍历生成。
//! 3. **单测完备性与行为校验**：覆盖全部 `NegotiatedBit` 与每条活跃能力的测试锚点。

use crate::hub::McpServerStateSummary;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// 单项规范能力支持状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    Supported,
    Partial,
    IntentionalOmit,
}

/// MCP `initialize` 握手中需要协商的客户端能力位枚举（单测校验完备性）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NegotiatedBit {
    ExperimentalMcpAppsUi,
    Roots,
    Sampling,
    Elicitation,
}

impl NegotiatedBit {
    /// 全量协商位清单，供完备性单测逐项比对。
    pub const ALL: &[Self] = &[
        Self::ExperimentalMcpAppsUi,
        Self::Roots,
        Self::Sampling,
        Self::Elicitation,
    ];
}

/// 构造握手能力对象时的运行态环境选项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientCapBuildOptions {
    /// 仅当编译/运行于支持沙箱 iframe 的 Web 宿主时置 true；TUI 端恒为 false。
    pub enable_mcp_apps_iframe: bool,
    /// 仅当宿主接通 `DecisionRequestKind::McpElicitation` 时置 true。
    pub enable_elicitation: bool,
}

/// 能力矩阵单行条目。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct McpCapabilitySpec {
    pub id: &'static str,
    pub area: &'static str,
    pub status: CapabilityStatus,
    pub tier: &'static str,
    #[serde(skip)]
    pub negotiated_bit: Option<NegotiatedBit>,
    pub code_symbol: &'static str,
    pub test_symbol: &'static str,
    pub rationale: &'static str,
}

// ~keep 机械锁一：宏展开时在编译期校验真实 Rust 符号存在性，重命名或删除实现会直接触发编译失败。
macro_rules! verify_symbol {
    (type $sym:path) => {
        const _: () = {
            fn _assert_type_exists<T: ?Sized>() {}
            let _ = _assert_type_exists::<$sym>;
        };
    };
    (fn $sym:path) => {
        const _: () = {
            let _ = $sym;
        };
    };
    (none) => {};
}

macro_rules! cap_entry {
    (
        id: $id:literal,
        area: $area:literal,
        status: $status:expr,
        tier: $tier:literal,
        bit: $bit:expr,
        anchor: type $sym:path,
        test: $test_sym:literal,
        rationale: $rationale:literal $(,)?
    ) => {{
        verify_symbol!(type $sym);
        McpCapabilitySpec {
            id: $id,
            area: $area,
            status: $status,
            tier: $tier,
            negotiated_bit: $bit,
            code_symbol: stringify!($sym),
            test_symbol: $test_sym,
            rationale: $rationale,
        }
    }};
    (
        id: $id:literal,
        area: $area:literal,
        status: $status:expr,
        tier: $tier:literal,
        bit: $bit:expr,
        anchor: fn $sym:path,
        test: $test_sym:literal,
        rationale: $rationale:literal $(,)?
    ) => {{
        verify_symbol!(fn $sym);
        McpCapabilitySpec {
            id: $id,
            area: $area,
            status: $status,
            tier: $tier,
            negotiated_bit: $bit,
            code_symbol: stringify!($sym),
            test_symbol: $test_sym,
            rationale: $rationale,
        }
    }};
    (
        id: $id:literal,
        area: $area:literal,
        status: $status:expr,
        tier: $tier:literal,
        bit: $bit:expr,
        anchor: none,
        test: $test_sym:literal,
        rationale: $rationale:literal $(,)?
    ) => {{
        verify_symbol!(none);
        McpCapabilitySpec {
            id: $id,
            area: $area,
            status: $status,
            tier: $tier,
            negotiated_bit: $bit,
            code_symbol: "-",
            test_symbol: $test_sym,
            rationale: $rationale,
        }
    }};
}

/// 唯一真源的 MCP 客户端能力常量表（编译 → 握手 → 单测 → CLI 文档四位一体）。
pub const MCP_CLIENT_CAPABILITIES: &[McpCapabilitySpec] = &[
    cap_entry!(
        id: "transport.stdio",
        area: "transport",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: type crate::transport::StdioMcpConnection,
        test: "stdio_transport_handshake_tools_resources_prompts",
        rationale: "本地子进程 Stdio JSON-RPC 2.0，Drop 时自动回收子进程。",
    ),
    cap_entry!(
        id: "transport.streamable_http",
        area: "transport",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: type crate::transport::StreamableHttpMcpConnection,
        test: "streamable_http_handshake_sse_session_and_401_needs_auth",
        rationale: "Streamable HTTP（JSON + SSE + Mcp-Session-Id），取代旧 SSE。",
    ),
    cap_entry!(
        id: "transport.legacy_sse",
        area: "transport",
        status: CapabilityStatus::IntentionalOmit,
        tier: "omit",
        bit: None,
        anchor: none,
        test: "capability_matrix_enforces_intentional_omits",
        rationale: "果断舍弃已淘汰的旧 HTTP+SSE 传输，避免双轨维护包袱。",
    ),
    cap_entry!(
        id: "auth.oauth2_1_pkce",
        area: "auth",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: fn crate::oauth::validate_callback_query,
        test: "oauth21_pkce_state_iss_and_rfc9728_discovery",
        rationale: "OAuth 2.1（PKCE S256 + state + iss）；后台 401 仅标 NeedsAuth 不抢焦点。",
    ),
    cap_entry!(
        id: "lifecycle.non_blocking_warmup",
        area: "lifecycle",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: fn crate::hub::McpHub::start_warmup,
        test: "hub_non_blocking_warmup_and_generation_guard",
        rationale: "configured-only 后台并发预热与 generation: u64 世代号保护重连。",
    ),
    cap_entry!(
        id: "tools.gateway_defer",
        area: "tools",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: fn crate::gateway::resolve_tool_exposure_mode,
        test: "gateway_meta_tools_and_native_defer_loading_upgrade",
        rationale: "常驻轻量 Gateway 元工具 + 经 native_defer_loading_enabled 透明升级。",
    ),
    cap_entry!(
        id: "tools.list_changed",
        area: "tools",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: fn crate::hub::McpHub::handle_tools_list_changed,
        test: "hub_tools_list_changed_refreshes_catalog_and_delta",
        rationale: "支持 tools/list_changed 增量刷新目录并推进 revision。",
    ),
    cap_entry!(
        id: "context.turn_boundary_delta",
        area: "context",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: fn crate::delta::compute_next_context_delta,
        test: "context_delta_idempotent_truncation_and_unready_mention",
        rationale: "Turn 边界幂等 Fact::ExtensionFact(namespace=context.delta, ext_type=mcp)。",
    ),
    cap_entry!(
        id: "resources.read",
        area: "resources",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: type crate::gateway::McpReadResource,
        test: "stdio_transport_handshake_tools_resources_prompts",
        rationale: "核心 resources/read 桥，兼作后续 MCP Apps ui:// 资源读取入口。",
    ),
    cap_entry!(
        id: "prompts.get",
        area: "prompts",
        status: CapabilityStatus::Supported,
        tier: "tier1",
        bit: None,
        anchor: type crate::gateway::McpGetPrompt,
        test: "stdio_transport_handshake_tools_resources_prompts",
        rationale: "核心 prompts/get 提示模板读取。",
    ),
    cap_entry!(
        id: "ui.mcp_apps",
        area: "ui",
        status: CapabilityStatus::Partial,
        tier: "tier2",
        bit: Some(NegotiatedBit::ExperimentalMcpAppsUi),
        anchor: type crate::gateway::McpReadResource,
        test: "capability_matrix_wire_derivation_for_tui_and_web",
        rationale: "仅 Web 沙箱宿主协商 io.modelcontextprotocol/ui；TUI 显式不宣称并纯文本降级。",
    ),
    cap_entry!(
        id: "client.elicitation",
        area: "client",
        status: CapabilityStatus::Partial,
        tier: "tier2",
        bit: Some(NegotiatedBit::Elicitation),
        anchor: fn crate::capabilities::build_wire_client_capabilities,
        test: "capability_matrix_wire_derivation_for_tui_and_web",
        rationale: "预留桥接 DecisionRequestKind::McpElicitation，默认关闭。",
    ),
    cap_entry!(
        id: "client.roots",
        area: "client",
        status: CapabilityStatus::IntentionalOmit,
        tier: "omit",
        bit: Some(NegotiatedBit::Roots),
        anchor: none,
        test: "capability_matrix_enforces_intentional_omits",
        rationale: "有意舍弃 deprecated roots，项目根由 [[Thread]] 与 ExecDriver 统一管理。",
    ),
    cap_entry!(
        id: "client.sampling",
        area: "client",
        status: CapabilityStatus::IntentionalOmit,
        tier: "omit",
        bit: Some(NegotiatedBit::Sampling),
        anchor: none,
        test: "capability_matrix_enforces_intentional_omits",
        rationale: "有意舍弃服务端反向 sampling，避免绕过内核预算熔断与 [[DecisionGate]]。",
    ),
];

/// 机械锁二：发往 MCP Server 的 `initialize.params.capabilities` 唯一构造入口，直接由 `MCP_CLIENT_CAPABILITIES` 遍历派生。
pub fn build_wire_client_capabilities(opts: ClientCapBuildOptions) -> Value {
    let mut root = Map::new();
    let mut experimental = Map::new();

    for spec in MCP_CLIENT_CAPABILITIES {
        let Some(bit) = spec.negotiated_bit else {
            continue;
        };
        if spec.status == CapabilityStatus::IntentionalOmit {
            continue;
        }
        match bit {
            NegotiatedBit::ExperimentalMcpAppsUi if opts.enable_mcp_apps_iframe => {
                experimental.insert(
                    "io.modelcontextprotocol/ui".into(),
                    json!({ "mimeTypes": ["text/html;profile=mcp-app"] }),
                );
            }
            NegotiatedBit::Elicitation if opts.enable_elicitation => {
                root.insert("elicitation".into(), json!({}));
            }
            NegotiatedBit::Roots | NegotiatedBit::Sampling => {}
            _ => {}
        }
    }

    if !experimental.is_empty() {
        root.insert("experimental".into(), Value::Object(experimental));
    }
    Value::Object(root)
}

/// 渲染面向人类与文档的 Markdown 能力表（供 `xylitol mcp capabilities --format markdown`）。
pub fn render_capabilities_markdown(live: Option<&[McpServerStateSummary]>) -> String {
    let mut out = String::new();
    out.push_str("# XYlitol MCP Client Capabilities (Code-as-SSOT)\n\n");
    out.push_str("| Capability | Area | Status | Tier | Code Symbol | Test | Rationale |\n");
    out.push_str("|---|---|---|---|---|---|---|\n");
    for cap in MCP_CLIENT_CAPABILITIES {
        let status = match cap.status {
            CapabilityStatus::Supported => "supported",
            CapabilityStatus::Partial => "partial",
            CapabilityStatus::IntentionalOmit => "intentional_omit",
        };
        out.push_str(&format!(
            "| `{}` | {} | `{}` | {} | `{}` | `{}` | {} |\n",
            cap.id, cap.area, status, cap.tier, cap.code_symbol, cap.test_symbol, cap.rationale
        ));
    }
    if let Some(servers) = live {
        out.push_str("\n## Live Servers\n\n");
        if servers.is_empty() {
            out.push_str("_No MCP servers configured._\n");
        } else {
            out.push_str("| Server | Phase | Tools | Generation | Last Error |\n");
            out.push_str("|---|---|---|---|---|\n");
            for s in servers {
                out.push_str(&format!(
                    "| `{}` | `{:?}` | {} | {} | {} |\n",
                    s.server_id,
                    s.phase,
                    s.tool_count,
                    s.generation,
                    s.last_error.as_deref().unwrap_or("-")
                ));
            }
        }
    }
    out
}

/// 渲染机器可读 JSON 能力表（供 `xylitol mcp capabilities --format json`）。
pub fn render_capabilities_json(live: Option<&[McpServerStateSummary]>) -> Value {
    json!({
        "capabilities": MCP_CLIENT_CAPABILITIES,
        "live_servers": live,
    })
}

#[cfg(test)]
mod capability_matrix_guard {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_negotiated_bit_appears_exactly_once_and_wire_matches_table() {
        let mut seen_bits = HashSet::new();
        let mut seen_ids = HashSet::new();

        for cap in MCP_CLIENT_CAPABILITIES {
            assert!(
                seen_ids.insert(cap.id),
                "duplicate capability id `{}`",
                cap.id
            );
            assert!(
                !cap.test_symbol.is_empty(),
                "capability `{}` must bind a test_symbol",
                cap.id
            );
            if cap.status != CapabilityStatus::IntentionalOmit {
                assert_ne!(
                    cap.code_symbol, "-",
                    "active capability `{}` must anchor a real Rust symbol",
                    cap.id
                );
            }
            if let Some(bit) = cap.negotiated_bit {
                assert!(
                    seen_bits.insert(bit),
                    "duplicate NegotiatedBit `{bit:?}` in MCP_CLIENT_CAPABILITIES"
                );
            }
        }

        for expected in NegotiatedBit::ALL {
            assert!(
                seen_bits.contains(expected),
                "missing NegotiatedBit `{expected:?}` from MCP_CLIENT_CAPABILITIES"
            );
        }

        let tui_wire = build_wire_client_capabilities(ClientCapBuildOptions::default());
        assert!(tui_wire.get("roots").is_none());
        assert!(tui_wire.get("sampling").is_none());
        assert!(tui_wire.get("experimental").is_none());

        let web_wire = build_wire_client_capabilities(ClientCapBuildOptions {
            enable_mcp_apps_iframe: true,
            enable_elicitation: false,
        });
        assert!(web_wire.get("roots").is_none());
        assert!(web_wire.get("sampling").is_none());
        assert!(web_wire["experimental"]["io.modelcontextprotocol/ui"].is_object());
    }
}
