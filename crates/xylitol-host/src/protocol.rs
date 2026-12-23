//! 客户端中立的 CS 协议帧定义（UDS 换行 JSON 与回环 HTTP/WebSocket 共用同一套契约）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use xylitol_sdk::*;

/// `SurfacePayload` 经 `Fact::ExtensionFact` 透传时的标准命名空间与类型名。
pub const SURFACE_EXTENSION_NAMESPACE: &str = "ui.surface";
pub const SURFACE_EXTENSION_TYPE: &str = "surface.present";

/// `McpContextDelta` 经 `Fact::ExtensionFact` 落盘时的标准命名空间与类型名。
pub const CONTEXT_DELTA_NAMESPACE: &str = "context.delta";
pub const MCP_CONTEXT_DELTA_EXT_TYPE: &str = "mcp";

/// 请求主体角色（薄占位，为未来多人协作与只读分享预留，V1 本地默认 `Admin`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalRole {
    Viewer,
    Participant,
    Editor,
    Admin,
}

/// 请求主体身份声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub actor_id: String,
    pub role: PrincipalRole,
}

impl Principal {
    /// V1 本地单用户默认主体。
    pub fn local_admin() -> Self {
        Self {
            actor_id: "local".into(),
            role: PrincipalRole::Admin,
        }
    }

    /// 构造只读观察者主体。
    pub fn viewer(actor_id: impl Into<String>) -> Self {
        Self {
            actor_id: actor_id.into(),
            role: PrincipalRole::Viewer,
        }
    }

    /// 当前角色是否允许执行写状态命令。
    pub fn can_mutate(&self) -> bool {
        !matches!(self.role, PrincipalRole::Viewer)
    }
}

/// 单台 MCP Server 的运行态阶段（供 Footer 与只读查询展示）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpServerPhase {
    Connecting,
    Ready,
    NeedsAuth,
    Failed,
    Disabled,
}

/// 只读 MCP Server 状态摘要（零 `rmcp` 类型泄漏）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerStatus {
    pub server_id: String,
    pub phase: McpServerPhase,
    pub tool_count: usize,
    pub generation: u64,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// 不透明客户端 UI 扩展槽载荷：守住「人眼所见 ≈ Agent 所见」双向可读底线。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfacePayload {
    pub surface_id: String,
    pub kind: String,
    #[serde(default = "default_surface_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub title: Option<String>,
    /// 供模型与自动化消费的机器可读精简态。
    pub state_text: String,
    /// TUI 或未知 `kind` 时的确定性纯文本降级渲染。
    pub fallback_text: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

fn default_surface_schema_version() -> u32 {
    1
}

/// 客户端发往 `xylitol-host` 的请求信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostRequestEnvelope {
    pub request_id: String,
    pub request: HostRequest,
}

/// 客户端中立 RPC 动词面（供 `nsh` TUI/Web、CLI `print` 与 ACP/OAR/Herdr 适配器复用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum HostRequest {
    Health,
    GetMcpStatus,
    OpenOrAttachThread {
        project_root: PathBuf,
        #[serde(default)]
        worktree_path: Option<PathBuf>,
        #[serde(default)]
        session_id: Option<SessionId>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        initial_goal: Option<String>,
    },
    SubmitInput {
        thread_id: ThreadId,
        content: String,
        #[serde(default)]
        attachments: Vec<CasRef>,
        source: String,
        #[serde(default)]
        idempotency_key: Option<IdempotencyKey>,
    },
    CancelTurn {
        thread_id: ThreadId,
    },
    RewindProject {
        thread_id: ThreadId,
        target_checkpoint_id: CheckpointId,
        scope: RewindScope,
    },
    ResolveDecision {
        decision_token: DecisionToken,
        outcome: DecisionOutcome,
        #[serde(default)]
        actor: Option<String>,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        idempotency_key: Option<IdempotencyKey>,
    },
    GetSessionView {
        session_id: SessionId,
    },
    SubscribeFacts {
        from_global_seq: u64,
        #[serde(default)]
        thread_id: Option<ThreadId>,
        #[serde(default)]
        include_ephemeral: bool,
    },
}

/// `open_or_attach_thread` 返回的完整附着视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachThreadResponse {
    pub thread: ThreadProjection,
    pub active_epoch: Option<ContextEpochProjection>,
    pub pending_decisions: Vec<PendingDecisionProjection>,
}

/// `xylitol-host` 发往客户端的响应或推送帧。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum HostFrame {
    Response {
        request_id: String,
        ok: bool,
        #[serde(default)]
        result: Option<serde_json::Value>,
        #[serde(default)]
        error: Option<String>,
    },
    Fact {
        envelope: Box<FactEnvelope>,
    },
    Delta {
        delta: Box<EphemeralDelta>,
    },
}

impl HostFrame {
    pub fn ok(request_id: String, value: impl Serialize) -> Self {
        Self::Response {
            request_id,
            ok: true,
            result: Some(serde_json::to_value(value).unwrap_or(serde_json::Value::Null)),
            error: None,
        }
    }

    pub fn err(request_id: String, msg: impl Into<String>) -> Self {
        Self::Response {
            request_id,
            ok: false,
            result: None,
            error: Some(msg.into()),
        }
    }
}
