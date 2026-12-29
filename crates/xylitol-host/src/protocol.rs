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

/// 单次 `cas.put` 允许暂存的原始字节上限（16 MiB）。
pub const PUT_CAS_BLOB_MAX_BYTES: usize = 16 * 1024 * 1024;
/// 单次 `thread.submit` 允许携带的附件条数上限。
pub const SUBMIT_MAX_ATTACHMENTS: usize = 16;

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
        thread_id: Option<ThreadId>,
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
    /// 客户端将本地文件或内存数据暂存进 CAS，返回可引用的 `CasRef`。
    PutCasBlob {
        data_base64: String,
        content_type: String,
        #[serde(default)]
        filename: Option<String>,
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
    ListThreads {
        #[serde(default)]
        project_root: Option<PathBuf>,
        #[serde(default)]
        session_id: Option<SessionId>,
        #[serde(default)]
        include_archived: bool,
        #[serde(default)]
        limit: Option<u32>,
    },
    CreateThread {
        project_root: PathBuf,
        #[serde(default)]
        worktree_path: Option<PathBuf>,
        #[serde(default)]
        session_id: Option<SessionId>,
        #[serde(default)]
        parent_thread_id: Option<ThreadId>,
        #[serde(default)]
        fork_at_seq: Option<u64>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        initial_goal: Option<String>,
        #[serde(default)]
        model_id: Option<String>,
        #[serde(default)]
        profile_name: Option<String>,
    },
    ListModels {
        #[serde(default)]
        thread_id: Option<ThreadId>,
    },
    SwitchModel {
        thread_id: ThreadId,
        model_id: String,
        #[serde(default)]
        profile_name: Option<String>,
        #[serde(default)]
        reasoning_effort: Option<String>,
        #[serde(default)]
        mode: Option<SwitchMode>,
        #[serde(default)]
        dry_run: bool,
    },
    CompactEpoch {
        thread_id: ThreadId,
        #[serde(default)]
        instructions: Option<String>,
    },
    #[serde(rename = "markdown_mermaid")]
    RenderMermaid {
        source: String,
        width: u64,
        #[serde(default)]
        channel: Option<crate::mermaid::MermaidChannel>,
    },
    ListProjectFiles {
        #[serde(default)]
        thread_id: Option<ThreadId>,
        #[serde(default)]
        project_root: Option<PathBuf>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
    },
    ListSkills {
        #[serde(default)]
        thread_id: Option<ThreadId>,
        #[serde(default)]
        project_root: Option<PathBuf>,
    },
    ReadCasBlob {
        blake3: String,
        #[serde(default)]
        thread_id: Option<ThreadId>,
        #[serde(default)]
        offset: Option<u64>,
        #[serde(default)]
        tail_bytes: Option<u64>,
        #[serde(default)]
        max_bytes: Option<u64>,
    },
}

/// 单次硬顶读取的 CAS 字节数。
pub const READ_CAS_BLOB_MAX_BYTES: usize = 65_536;
/// `project.files` 返回文件数硬顶。
pub const LIST_PROJECT_FILES_HARD_CAP: usize = 50;

/// 模型切换模式：`auto` 按工具契约哈希双轨分流。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchMode {
    Auto,
    InPlace,
    Handoff,
    Fork,
}

impl SwitchMode {
    /// 返回线协议动词值。
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::InPlace => "in_place",
            Self::Handoff => "handoff",
            Self::Fork => "fork",
        }
    }
}

/// `thread.list` 的单条线程摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadSummary {
    pub thread_id: ThreadId,
    pub session_id: Option<SessionId>,
    pub project_root: PathBuf,
    pub parent_thread_id: Option<ThreadId>,
    pub status: ThreadStatus,
    pub head_thread_seq: u64,
    pub active_model_id: Option<String>,
    pub title: Option<String>,
    pub updated_at_ms: i64,
}

/// `thread.list` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListThreadsResponse {
    pub threads: Vec<ThreadSummary>,
}

/// `model.list` 的单条模型视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCatalogView {
    pub model_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub provider_name: Option<String>,
    pub profile_name: String,
    pub context_window: Option<u64>,
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    #[serde(default)]
    pub reasoning_levels: Vec<String>,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub matches_active_tool_manifest: Option<bool>,
    #[serde(default)]
    pub modalities: xylitol_providers::ModelModalities,
}

/// `model.list` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListModelsResponse {
    pub default_model_id: String,
    #[serde(default)]
    pub active_reasoning_effort: Option<String>,
    pub profiles: Vec<String>,
    pub models: Vec<ModelCatalogView>,
}

/// `model.switch` 响应（含预检与排队语义）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchModelResponse {
    pub thread_id: ThreadId,
    pub forked_thread_id: Option<ThreadId>,
    pub previous_model_id: String,
    pub target_model_id: String,
    pub profile_name: String,
    #[serde(default)]
    pub active_reasoning_effort: Option<String>,
    pub recommended_mode: String,
    pub resolved_mode: String,
    pub dry_run: bool,
    pub applied_immediately: bool,
    pub effective_at: String,
    pub tool_manifest_changed: bool,
    pub cold_cache_est_tokens: u64,
}

/// `epoch.compact` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactEpochResponse {
    pub closed_epoch_id: EpochId,
    pub new_epoch_id: EpochId,
    pub tokens_before: u64,
    pub tokens_after: u64,
    /// 前后 token 均为近似估算；摘要调用自身的 usage 为厂商返回的确定值。
    pub tokens_approximate: bool,
    pub ratio: f64,
    pub retained_user_turns: usize,
    pub summary_preview: String,
    pub summary_truncated: bool,
    pub usage: TokenUsage,
    pub plugin_id: String,
    pub plugin_version: String,
    pub handoff_cas_ref: Option<String>,
    pub audit_cas_ref: Option<String>,
}

/// `project.files` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFilesResponse {
    pub project_root: PathBuf,
    pub files: Vec<String>,
    pub truncated: bool,
}

/// `skill.list` 的极简技能摘要（绝不包含正文）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    pub path: String,
}

/// `skill.list` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListSkillsResponse {
    pub skills: Vec<SkillSummary>,
}

/// `cas.read` 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadCasBlobResponse {
    pub blake3: String,
    pub content: String,
    pub is_utf8: bool,
    pub byte_len: u64,
    pub offset: u64,
    pub truncated: bool,
}

/// `cas.put` 响应：刚写入 CAS 的对象引用。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PutCasBlobResponse {
    pub cas_ref: CasRef,
}

/// 排队待下个轮次边界生效的线程级模型切换。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingThreadSwitch {
    pub model_id: String,
    pub profile_name: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub mode: SwitchMode,
    pub dry_run: bool,
}

/// `open_or_attach_thread` 返回的完整附着视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachThreadResponse {
    pub thread: ThreadProjection,
    pub active_epoch: Option<ContextEpochProjection>,
    pub pending_decisions: Vec<PendingDecisionProjection>,
    #[serde(default)]
    pub active_reasoning_effort: Option<String>,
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
