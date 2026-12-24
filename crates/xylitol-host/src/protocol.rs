//! 客户端中立的 CS 协议帧定义（UDS 换行 JSON 与回环 HTTP/WebSocket 共用同一套契约）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use xylitol_sdk::*;

/// `SurfacePayload` 经 `Fact::ExtensionFact` 透传时的标准命名空间与类型名。
pub const SURFACE_EXTENSION_NAMESPACE: &str = "ui.surface";
pub const SURFACE_EXTENSION_TYPE: &str = "surface.present";
/// `Surface` 账本扩展事实的写入类型。
pub const SURFACE_EXT_UPSERT: &str = "upsert";
pub const SURFACE_EXT_PATCH: &str = "patch";
pub const SURFACE_EXT_CLOSE: &str = "close";
/// 单条 Surface 的内联 HTML 上限与 `state_text` 字节上限。
pub const SURFACE_INLINE_HTML_LIMIT: usize = 48 * 1024;
pub const SURFACE_STATE_TEXT_MAX_BYTES: usize = 4 * 1024;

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

/// `Principal` 可见作用域：未限制、限定单个 `[[Session]]` 或单个 `[[Thread]]`。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PrincipalScope {
    #[default]
    All,
    Session {
        session_id: SessionId,
    },
    Thread {
        thread_id: ThreadId,
    },
}

/// 请求主体身份声明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub actor_id: String,
    pub role: PrincipalRole,
    #[serde(default)]
    pub scope: PrincipalScope,
    #[serde(default)]
    pub invite_id: Option<String>,
}

impl Principal {
    /// V1 本地单用户默认主体。
    pub fn local_admin() -> Self {
        Self {
            actor_id: "local".into(),
            role: PrincipalRole::Admin,
            scope: PrincipalScope::All,
            invite_id: None,
        }
    }

    /// 构造只读观察者主体。
    pub fn viewer(actor_id: impl Into<String>) -> Self {
        Self {
            actor_id: actor_id.into(),
            role: PrincipalRole::Viewer,
            scope: PrincipalScope::All,
            invite_id: None,
        }
    }

    /// 当前角色是否允许执行写状态命令。
    pub fn can_mutate(&self) -> bool {
        !matches!(self.role, PrincipalRole::Viewer)
    }
}

/// 邀请摘要（绝不包含明文令牌，明文仅在创建响应中返回一次）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteSummary {
    pub invite_id: String,
    pub label: String,
    pub role: PrincipalRole,
    pub scope: PrincipalScope,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub revoked: bool,
}

/// 创建邀请的响应：`invite` 可展示/持久化，`token` 仅此一次返回。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedInviteResponse {
    pub invite: InviteSummary,
    pub token: String,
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
    pub revision: u64,
    #[serde(default)]
    pub title: Option<String>,
    /// 供模型与自动化消费的机器可读精简态。
    pub state_text: String,
    /// TUI 或未知 `kind` 时的确定性纯文本降级渲染。
    pub fallback_text: String,
    #[serde(default)]
    pub blocks: Vec<SurfaceBlock>,
    #[serde(default)]
    pub actions: Vec<SurfaceAction>,
    #[serde(default)]
    pub html: Option<PayloadOrCas>,
    #[serde(default)]
    pub data: serde_json::Value,
    #[serde(default)]
    pub updated_by: Option<String>,
}

fn default_surface_schema_version() -> u32 {
    1
}

/// 轨道 1 固定声明式原语集合：只允许这 6 种，避免退化为不可信代码执行面。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SurfaceBlock {
    Markdown {
        text: String,
    },
    Kv {
        items: Vec<(String, String)>,
    },
    Checklist {
        id: String,
        items: Vec<ChecklistItem>,
    },
    Select {
        id: String,
        label: String,
        options: Vec<SelectOption>,
        #[serde(default)]
        selected: Option<String>,
    },
    Input {
        id: String,
        label: String,
        value: String,
        #[serde(default)]
        placeholder: Option<String>,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
}

/// `Checklist` 原语的单行状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub checked: bool,
}

/// `Select` 原语的单个选项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// 结构化动作按钮：点击先同步静默补丁，再携带锚点开启/推进轮次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
}

/// 静默态补丁输入：前三种对应轨道 1 声明式控件，`Raw` 供轨道 2 富视图回传。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SurfacePatchInput {
    ToggleChecklist {
        block_id: String,
        item_id: String,
        checked: bool,
    },
    SetSelect {
        block_id: String,
        value: String,
    },
    SetInput {
        block_id: String,
        value: String,
    },
    Raw {
        #[serde(default)]
        data_patch: serde_json::Value,
        #[serde(default)]
        state_text: Option<String>,
    },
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
    Authenticate {
        token: String,
    },
    CreateInvite {
        label: String,
        role: PrincipalRole,
        #[serde(default)]
        scope: PrincipalScope,
        #[serde(default)]
        ttl_secs: Option<u64>,
    },
    ListInvites,
    RevokeInvite {
        invite_id: String,
    },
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
    SurfacePatch {
        thread_id: ThreadId,
        surface_id: String,
        expected_revision: u64,
        patch: SurfacePatchInput,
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
