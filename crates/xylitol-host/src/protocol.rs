//! 客户端中立的 CS 协议帧定义（UDS 换行 JSON 与回环 HTTP/WebSocket 共用同一套契约）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use xylitol_sdk::*;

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
