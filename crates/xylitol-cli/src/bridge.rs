//! `nsh/host` 极薄 CS 通道桥：仅暴露受控窄动词，底层经本机 UDS 直通 `xylitol-host`。
//!
//! 绝不向 TSX JS 暴露 SQLite 句柄、API Key 或本地文件系统权限。

#[cfg(unix)]
use crate::client::UdsClient;
#[cfg(unix)]
use base64::Engine as _;
use nsh_platform_tui::HostChannel;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use xylitol_host::{HostFrame, HostRequest, SurfacePatchInput, SwitchMode};
use xylitol_sdk::{DecisionOutcome, DecisionToken, IdempotencyKey, SessionId, ThreadId};

/// 允许 TSX 侧调用的受控 `nsh/host` 动词白名单（与 `app/nsh.json` 的 `capabilities.host` 对齐）。
pub const ALLOWED_HOST_METHODS: &[&str] = &[
    "thread.attach",
    "thread.list",
    "thread.create",
    "thread.submit",
    "thread.cancel",
    "model.list",
    "model.switch",
    "epoch.compact",
    "project.files",
    "skill.list",
    "cas.read",
    "cas.put",
    "surface.patch",
    "decision.resolve",
    "session.get",
    "stream.subscribe",
    "mcp.status",
];

/// 为内嵌 `nsh` TUI 装配 `HostChannel`，绑定 `host.params` 与全部受控动词处理器。
#[cfg(unix)]
pub fn configure_host_channel(
    channel: &HostChannel,
    uds_path: PathBuf,
    project_root: &Path,
    rt: tokio::runtime::Handle,
) {
    let mut params = Map::new();
    params.insert(
        "projectRoot".into(),
        Value::String(project_root.to_string_lossy().into_owned()),
    );
    params.insert("target".into(), Value::String("tui".into()));
    params.insert(
        "version".into(),
        Value::String(env!("CARGO_PKG_VERSION").into()),
    );
    channel.set_params(params);

    register_unary_handler(
        channel,
        "thread.attach",
        &uds_path,
        &rt,
        decode_thread_attach,
    );

    register_unary_handler(
        channel,
        "thread.submit",
        &uds_path,
        &rt,
        decode_thread_submit,
    );

    register_unary_handler(channel, "thread.cancel", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        Ok(HostRequest::CancelTurn { thread_id })
    });

    register_unary_handler(channel, "surface.patch", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        let surface_id = data
            .get("surface_id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| "missing surface_id".to_owned())?;
        let expected_revision = data
            .get("expected_revision")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let patch: SurfacePatchInput = serde_json::from_value(
            data.get("patch")
                .cloned()
                .ok_or_else(|| "missing patch".to_owned())?,
        )
        .map_err(|e| format!("invalid patch: {e}"))?;
        Ok(HostRequest::SurfacePatch {
            thread_id,
            surface_id,
            expected_revision,
            patch,
        })
    });

    register_unary_handler(channel, "decision.resolve", &uds_path, &rt, |data| {
        let decision_token = data
            .get("decision_token")
            .and_then(Value::as_str)
            .map(DecisionToken::from)
            .ok_or_else(|| "missing decision_token".to_owned())?;
        let outcome: DecisionOutcome = serde_json::from_value(
            data.get("outcome")
                .cloned()
                .ok_or_else(|| "missing outcome".to_owned())?,
        )
        .map_err(|e| format!("invalid outcome: {e}"))?;
        let actor = data
            .get("actor")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let reason = data
            .get("reason")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let idempotency_key = data
            .get("idempotency_key")
            .and_then(Value::as_str)
            .map(IdempotencyKey::from);
        Ok(HostRequest::ResolveDecision {
            decision_token,
            outcome,
            actor,
            reason,
            idempotency_key,
        })
    });

    register_unary_handler(channel, "session.get", &uds_path, &rt, |data| {
        let session_id = data
            .get("session_id")
            .and_then(Value::as_str)
            .map(SessionId::from)
            .ok_or_else(|| "missing session_id".to_owned())?;
        Ok(HostRequest::GetSessionView { session_id })
    });

    register_unary_handler(channel, "thread.list", &uds_path, &rt, |data| {
        let project_root = data
            .get("project_root")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let session_id = data
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(SessionId::from);
        let include_archived = data
            .get("include_archived")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = data
            .get("limit")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok());
        Ok(HostRequest::ListThreads {
            project_root,
            session_id,
            include_archived,
            limit,
        })
    });

    register_unary_handler(channel, "thread.create", &uds_path, &rt, |data| {
        let project_root = data
            .get("project_root")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| "missing project_root".to_owned())?;
        let worktree_path = data
            .get("worktree_path")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let session_id = data
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(SessionId::from);
        let parent_thread_id = data
            .get("parent_thread_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ThreadId::from);
        let fork_at_seq = data.get("fork_at_seq").and_then(Value::as_u64);
        let title = data
            .get("title")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let initial_goal = data
            .get("initial_goal")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let model_id = data
            .get("model_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let profile_name = data
            .get("profile_name")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        Ok(HostRequest::CreateThread {
            project_root,
            worktree_path,
            session_id,
            parent_thread_id,
            fork_at_seq,
            title,
            initial_goal,
            model_id,
            profile_name,
        })
    });

    register_unary_handler(channel, "model.list", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ThreadId::from);
        Ok(HostRequest::ListModels { thread_id })
    });

    register_unary_handler(channel, "model.switch", &uds_path, &rt, decode_model_switch);

    register_unary_handler(channel, "epoch.compact", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .map(ThreadId::from)
            .ok_or_else(|| "missing thread_id".to_owned())?;
        let instructions = data
            .get("instructions")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        Ok(HostRequest::CompactEpoch {
            thread_id,
            instructions,
        })
    });

    register_unary_handler(channel, "project.files", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ThreadId::from);
        let project_root = data
            .get("project_root")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let query = data
            .get("query")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let limit = data
            .get("limit")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok());
        Ok(HostRequest::ListProjectFiles {
            thread_id,
            project_root,
            query,
            limit,
        })
    });

    register_unary_handler(channel, "skill.list", &uds_path, &rt, |data| {
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ThreadId::from);
        let project_root = data
            .get("project_root")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Ok(HostRequest::ListSkills {
            thread_id,
            project_root,
        })
    });

    register_unary_handler(channel, "cas.read", &uds_path, &rt, |data| {
        let blake3 = data
            .get("blake3")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| "missing blake3".to_owned())?;
        let thread_id = data
            .get("thread_id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ThreadId::from);
        let offset = data.get("offset").and_then(Value::as_u64);
        let tail_bytes = data.get("tail_bytes").and_then(Value::as_u64);
        let max_bytes = data.get("max_bytes").and_then(Value::as_u64);
        Ok(HostRequest::ReadCasBlob {
            blake3,
            thread_id,
            offset,
            tail_bytes,
            max_bytes,
        })
    });

    register_unary_handler(channel, "cas.put", &uds_path, &rt, decode_cas_put);

    register_unary_handler(channel, "mcp.status", &uds_path, &rt, |_data| {
        Ok(HostRequest::GetMcpStatus)
    });

    // ~keep 订阅转发必须使用 HostCall::sender()，确保 TSX 热重载替换引擎时旧 UDS 转发协程自动关闭不泄漏。
    let sub_uds = uds_path;
    let sub_rt = rt;
    channel.handle("stream.subscribe", move |call| {
        let data = call.data().clone();
        let sender = call.sender();
        let uds = sub_uds.clone();
        sub_rt.spawn(async move {
            let from_global_seq = data
                .get("from_global_seq")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let thread_id = data
                .get("thread_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ThreadId::from);
            let include_ephemeral = data
                .get("include_ephemeral")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            let client = match UdsClient::connect(&uds).await {
                Ok(c) => c,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            let (mut rx, ack_result) = match client
                .into_subscription_with_ack(from_global_seq, thread_id, include_ephemeral)
                .await
            {
                Ok(result) => result,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            call.resolve(ack_result);

            while let Some(frame) = rx.recv().await {
                if sender.is_closed() {
                    break;
                }
                match frame {
                    HostFrame::Fact { envelope } => {
                        if let Some(term_state) =
                            crate::term_status::state_from_fact(&envelope.payload)
                        {
                            crate::term_status::emit_stderr_status(term_state);
                        }
                        if let Ok(val) = serde_json::to_value(envelope)
                            && sender.send("host.fact", val).ok() != Some(true)
                        {
                            break;
                        }
                    }
                    HostFrame::Delta { delta } => {
                        if let Ok(val) = serde_json::to_value(delta)
                            && sender.send("host.delta", val).ok() != Some(true)
                        {
                            break;
                        }
                    }
                    HostFrame::Response { .. } => {}
                }
            }
        });
    });
}

#[cfg(unix)]
fn decode_thread_attach(data: &Value) -> Result<HostRequest, String> {
    let project_root = data
        .get("project_root")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| "missing project_root".to_owned())?;
    let session_id = data
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(SessionId::from);
    let thread_id = data
        .get("thread_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ThreadId::from);
    Ok(HostRequest::OpenOrAttachThread {
        project_root,
        worktree_path: None,
        session_id,
        thread_id,
        title: None,
        initial_goal: None,
    })
}

#[cfg(unix)]
fn decode_thread_submit(data: &Value) -> Result<HostRequest, String> {
    let thread_id = data
        .get("thread_id")
        .and_then(Value::as_str)
        .map(ThreadId::from)
        .ok_or_else(|| "missing thread_id".to_owned())?;
    let content = data
        .get("content")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| "missing content".to_owned())?;
    let attachments = match data.get("attachments") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => serde_json::from_value::<Vec<xylitol_sdk::CasRef>>(value.clone())
            .map_err(|err| format!("invalid attachments: {err}"))?,
    };
    let source = data
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("tui")
        .to_owned();
    let idempotency_key = data
        .get("idempotency_key")
        .and_then(Value::as_str)
        .map(IdempotencyKey::from);
    Ok(HostRequest::SubmitInput {
        thread_id,
        content,
        attachments,
        source,
        idempotency_key,
    })
}

#[cfg(unix)]
fn decode_cas_put(data: &Value) -> Result<HostRequest, String> {
    let content_type = data
        .get("content_type")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| "missing content_type".to_owned())?;
    let filename = data
        .get("filename")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let data_base64 = match data.get("data_base64").and_then(Value::as_str) {
        Some(encoded) => encoded.to_owned(),
        None => {
            // ~keep 仅本地 TUI 桥允许读取本地路径，Host 协议与 Web 入口绝不接受路径。
            let local_path = data
                .get("local_path")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "missing data_base64 or local_path".to_owned())?;
            let path = PathBuf::from(local_path);
            let metadata = std::fs::metadata(&path)
                .map_err(|err| format!("invalid local_path `{local_path}`: {err}"))?;
            if !metadata.is_file() {
                return Err(format!(
                    "invalid local_path `{local_path}`: not a regular file"
                ));
            }
            if metadata.len() > xylitol_host::PUT_CAS_BLOB_MAX_BYTES as u64 {
                return Err(format!(
                    "local_path `{local_path}` exceeds {} bytes",
                    xylitol_host::PUT_CAS_BLOB_MAX_BYTES
                ));
            }
            let bytes = std::fs::read(&path)
                .map_err(|err| format!("failed to read local_path `{local_path}`: {err}"))?;
            base64::engine::general_purpose::STANDARD.encode(bytes)
        }
    };
    Ok(HostRequest::PutCasBlob {
        data_base64,
        content_type,
        filename,
    })
}

#[cfg(unix)]
fn register_unary_handler<F>(
    channel: &HostChannel,
    name: &'static str,
    uds_path: &Path,
    rt: &tokio::runtime::Handle,
    decode: F,
) where
    F: Fn(&Value) -> Result<HostRequest, String> + Send + Sync + 'static,
{
    let uds = uds_path.to_path_buf();
    let handle = rt.clone();
    let decode = std::sync::Arc::new(decode);
    channel.handle(name, move |call| {
        let data = call.data().clone();
        let uds = uds.clone();
        let decode = std::sync::Arc::clone(&decode);
        handle.spawn(async move {
            let req = match decode(&data) {
                Ok(r) => r,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            match send_uds_unary(&uds, req).await {
                Ok(val) => call.resolve(val),
                Err(e) => call.reject(e),
            }
        });
    });
}

#[cfg(unix)]
async fn send_uds_unary(uds_path: &Path, req: HostRequest) -> Result<Value, String> {
    let mut client = UdsClient::connect(uds_path).await?;
    match client.rpc(req).await? {
        HostFrame::Response {
            ok: true, result, ..
        } => Ok(result.unwrap_or(Value::Null)),
        HostFrame::Response { error, .. } => Err(error.unwrap_or_else(|| "host rpc failed".into())),
        _ => Err("unexpected non-response frame".into()),
    }
}

#[cfg(unix)]
fn decode_model_switch(data: &Value) -> Result<HostRequest, String> {
    let thread_id = data
        .get("thread_id")
        .and_then(Value::as_str)
        .map(ThreadId::from)
        .ok_or_else(|| "missing thread_id".to_owned())?;
    let model_id = data
        .get("model_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| "missing model_id".to_owned())?;
    let profile_name = data
        .get("profile_name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let reasoning_effort = data
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let mode = match data.get("mode").and_then(Value::as_str) {
        None => None,
        Some("auto") => Some(SwitchMode::Auto),
        Some("in_place") => Some(SwitchMode::InPlace),
        Some("handoff") => Some(SwitchMode::Handoff),
        Some("fork") => Some(SwitchMode::Fork),
        Some(other) => return Err(format!("invalid switch mode `{other}`")),
    };
    let dry_run = data
        .get("dry_run")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(HostRequest::SwitchModel {
        thread_id,
        model_id,
        profile_name,
        reasoning_effort,
        mode,
        dry_run,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::{decode_cas_put, decode_model_switch, decode_thread_attach, decode_thread_submit};
    use serde_json::json;
    use xylitol_host::HostRequest;
    use xylitol_sdk::{CasRef, SessionId, ThreadId};

    #[test]
    fn decode_thread_attach_forwards_optional_thread_id_and_ignores_blank() {
        let with_id = decode_thread_attach(&json!({
            "project_root": "/repo",
            "session_id": "sess_1",
            "thread_id": "thr_exact"
        }))
        .expect("decode with thread_id");
        assert!(matches!(
            with_id,
            HostRequest::OpenOrAttachThread {
                session_id: Some(ref s),
                thread_id: Some(ref t),
                ..
            } if *s == SessionId::from("sess_1") && *t == ThreadId::from("thr_exact")
        ));

        let blank_id = decode_thread_attach(&json!({
            "project_root": "/repo",
            "session_id": "  ",
            "thread_id": ""
        }))
        .expect("decode with blank thread_id");
        assert!(matches!(
            blank_id,
            HostRequest::OpenOrAttachThread {
                session_id: None,
                thread_id: None,
                ..
            }
        ));
    }

    #[test]
    fn decode_thread_submit_forwards_attachments() {
        let attachment = CasRef {
            blake3: "a".repeat(64),
            byte_len: 12,
            preview: "preview".into(),
            content_type: "image/png".into(),
            truncated: false,
        };
        let decoded = decode_thread_submit(&json!({
            "thread_id": "thr_1",
            "content": "look at this",
            "source": "tui",
            "attachments": [attachment],
        }))
        .expect("decode submit");
        match decoded {
            HostRequest::SubmitInput {
                attachments,
                content,
                ..
            } => {
                assert_eq!(content, "look at this");
                assert_eq!(attachments.len(), 1);
                assert_eq!(attachments[0].blake3, "a".repeat(64));
                assert_eq!(attachments[0].content_type, "image/png");
            }
            other => panic!("unexpected request: {other:?}"),
        }

        let without = decode_thread_submit(&json!({
            "thread_id": "thr_1",
            "content": "plain",
        }))
        .expect("decode submit without attachments");
        assert!(matches!(
            without,
            HostRequest::SubmitInput { attachments, .. } if attachments.is_empty()
        ));
    }

    #[test]
    fn decode_cas_put_accepts_inline_base64_and_local_path() {
        let decoded = decode_cas_put(&json!({
            "data_base64": "aGVsbG8=",
            "content_type": "image/png",
            "filename": "pixel.png",
        }))
        .expect("decode cas.put");
        match decoded {
            HostRequest::PutCasBlob {
                data_base64,
                content_type,
                filename,
            } => {
                assert_eq!(data_base64, "aGVsbG8=");
                assert_eq!(content_type, "image/png");
                assert_eq!(filename.as_deref(), Some("pixel.png"));
            }
            other => panic!("unexpected request: {other:?}"),
        }

        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("sample.pdf");
        std::fs::write(&path, b"pdf-bytes").unwrap();
        let decoded = decode_cas_put(&json!({
            "local_path": path.to_string_lossy(),
            "content_type": "application/pdf",
        }))
        .expect("decode cas.put local_path");
        match decoded {
            HostRequest::PutCasBlob { data_base64, .. } => {
                assert_eq!(data_base64, "cGRmLWJ5dGVz");
            }
            other => panic!("unexpected request: {other:?}"),
        }
    }

    #[test]
    fn decode_model_switch_forwards_reasoning_effort_including_reset_empty_string() {
        let with_level = decode_model_switch(&json!({
            "thread_id": "thr_1",
            "model_id": "gpt-5.4",
            "reasoning_effort": "xhigh",
            "dry_run": true,
        }))
        .expect("decode model.switch with effort");
        assert!(matches!(
            with_level,
            HostRequest::SwitchModel {
                ref reasoning_effort,
                dry_run: true,
                ..
            } if reasoning_effort.as_deref() == Some("xhigh")
        ));

        let reset = decode_model_switch(&json!({
            "thread_id": "thr_1",
            "model_id": "gpt-5.4",
            "reasoning_effort": "",
        }))
        .expect("decode model.switch reset");
        assert!(matches!(
            reset,
            HostRequest::SwitchModel {
                ref reasoning_effort,
                ..
            } if reasoning_effort.as_deref() == Some("")
        ));

        let omitted = decode_model_switch(&json!({
            "thread_id": "thr_1",
            "model_id": "gpt-5.4",
        }))
        .expect("decode model.switch omitted");
        assert!(matches!(
            omitted,
            HostRequest::SwitchModel {
                reasoning_effort: None,
                ..
            }
        ));
    }
}
