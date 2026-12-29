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
#[cfg(unix)]
use std::sync::OnceLock;
use xylitol_host::primitives::exec::{
    TOOL_OUTPUT_CHUNK_MAX_BYTES, TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_OMISSION_MARKER,
    ToolOutputCoalescer,
};
use xylitol_host::{HostFrame, HostLockInfo, HostRequest, SurfacePatchInput, SwitchMode};
use xylitol_sdk::{
    DecisionOutcome, DecisionToken, EphemeralDelta, IdempotencyKey, SessionId, ThreadId,
};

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
    "markdown.mermaid",
    "frame.ticket",
];

/// `markdown.mermaid` 单次渲染允许的源码字节上限。
pub const MERMAID_MAX_SOURCE_BYTES: usize = xylitol_host::MERMAID_MAX_SOURCE_BYTES;

/// 桥接层对 `ToolOutputChunk` 的时间窗合并与单窗字节上限包装，保证 nsh 事件循环不被无界灌帧。
struct BridgeDeltaCoalescer {
    inner: ToolOutputCoalescer,
}

impl BridgeDeltaCoalescer {
    fn new() -> Self {
        Self {
            inner: ToolOutputCoalescer::new(
                TOOL_OUTPUT_COALESCE_WINDOW,
                TOOL_OUTPUT_CHUNK_MAX_BYTES,
            ),
        }
    }

    fn deadline(&self) -> Option<tokio::time::Instant> {
        self.inner.deadline()
    }

    fn flush(&mut self) -> Vec<EphemeralDelta> {
        self.inner.flush()
    }

    fn push(&mut self, delta: EphemeralDelta, now: tokio::time::Instant) -> Vec<EphemeralDelta> {
        let mut out = if self.inner.is_due(now) {
            self.inner.flush()
        } else {
            Vec::new()
        };
        match delta {
            EphemeralDelta::ToolOutputChunk {
                thread_id,
                correlation_id,
                tool_call_id,
                stream,
                chunk,
                offset_bytes,
            } => self.inner.push(
                thread_id,
                correlation_id,
                tool_call_id,
                stream,
                chunk,
                offset_bytes,
                now,
            ),
            other => {
                out.extend(self.inner.flush());
                out.push(other);
            }
        }
        out
    }
}

/// 为内嵌 `nsh` TUI 装配 `HostChannel`，绑定 `host.params` 与全部受控动词处理器。
#[cfg(unix)]
pub fn configure_host_channel(
    channel: &HostChannel,
    uds_path: PathBuf,
    project_root: &Path,
    rt: tokio::runtime::Handle,
) {
    configure_host_channel_with_lock(channel, uds_path, None, project_root, rt);
}

/// 为内嵌 `nsh` TUI 装配 `HostChannel`，并允许显式注入 `host.lock.json` 路径以兼容自定义 `--socket`。
#[cfg(unix)]
pub fn configure_host_channel_with_lock(
    channel: &HostChannel,
    uds_path: PathBuf,
    lock_path: Option<PathBuf>,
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

    let cas_put_uds = uds_path.clone();
    let cas_put_rt = rt.clone();
    channel.handle("cas.put", move |call| {
        let data = call.data().clone();
        let uds = cas_put_uds.clone();
        let handle = cas_put_rt.clone();
        handle.spawn(async move {
            // ~keep 本地媒体路径读取与 Base64 编码最大可达 16 MiB，移入阻塞池避免卡住 Tokio 异步工作线程。
            let req = match tokio::task::spawn_blocking(move || decode_cas_put(&data)).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    call.reject(e);
                    return;
                }
                Err(e) => {
                    call.reject(format!("cas.put decode task failed: {e}"));
                    return;
                }
            };
            match send_uds_unary(&uds, req).await {
                Ok(val) => call.resolve(val),
                Err(e) => call.reject(e),
            }
        });
    });

    register_unary_handler(channel, "mcp.status", &uds_path, &rt, |_data| {
        Ok(HostRequest::GetMcpStatus)
    });

    let mermaid_rt = rt.clone();
    channel.handle("markdown.mermaid", move |call| {
        let data = call.data().clone();
        let handle = mermaid_rt.clone();
        // ~keep Mermaid 布局是同步 CPU 密集工作，经 render_mermaid_async 放进阻塞池并附并发信号量与 2s 超时保护。
        handle.spawn(async move {
            match render_mermaid_host_value_async(&data).await {
                Ok(value) => call.resolve(value),
                Err(error) => call.reject(error),
            }
        });
    });

    let ticket_lock_path =
        lock_path.or_else(|| uds_path.parent().map(|dir| dir.join("host.lock.json")));
    let ticket_rt = rt.clone();
    channel.handle("frame.ticket", move |call| {
        let data = call.data().clone();
        let resolved_lock = ticket_lock_path.clone();
        let handle = ticket_rt.clone();
        handle.spawn(async move {
            let Some(lock_path) = resolved_lock else {
                call.reject("cannot locate host lock file".to_owned());
                return;
            };
            match request_frame_ticket(&lock_path, &data).await {
                Ok(value) => call.resolve(value),
                Err(error) => call.reject(error),
            }
        });
    });

    // ~keep 订阅转发必须单活可取消并使用 HostCall::sender()，确保切线程/重连/热重载时旧 UDS 连接与任务立刻释放且不再污染 term_status。
    let active_sub_cancel: std::sync::Arc<
        std::sync::Mutex<Option<tokio_util::sync::CancellationToken>>,
    > = std::sync::Arc::new(std::sync::Mutex::new(None));
    let active_sub_gen = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sub_uds = uds_path;
    let sub_rt = rt;
    channel.handle("stream.subscribe", move |call| {
        let data = call.data().clone();
        let sender = call.sender();
        let uds = sub_uds.clone();
        let cancel = tokio_util::sync::CancellationToken::new();
        let my_gen = active_sub_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let gen_counter = std::sync::Arc::clone(&active_sub_gen);
        if let Ok(mut guard) = active_sub_cancel.lock()
            && let Some(prev) = guard.replace(cancel.clone())
        {
            prev.cancel();
        }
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
            let connection_thread_id = thread_id.clone();

            let client = match tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    call.reject("subscription replaced".to_owned());
                    return;
                }
                res = UdsClient::connect(&uds) => res,
            } {
                Ok(c) => c,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            let (mut rx, ack_result) = match tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    call.reject("subscription replaced".to_owned());
                    return;
                }
                res = client.into_subscription_with_ack_cancellable(
                    from_global_seq,
                    thread_id,
                    include_ephemeral,
                    cancel.clone(),
                ) => res,
            } {
                Ok(result) => result,
                Err(e) => {
                    call.reject(e);
                    return;
                }
            };
            if cancel.is_cancelled() {
                call.reject("subscription replaced".to_owned());
                return;
            }
            call.resolve(ack_result);
            let _ = sender.send(
                "host.connection",
                serde_json::json!({
                    "state": "connected",
                    "thread_id": connection_thread_id.as_ref().map(|id| id.as_str()),
                }),
            );

            let mut coalescer = BridgeDeltaCoalescer::new();
            let flush_tool_output = |coalescer: &mut BridgeDeltaCoalescer| -> bool {
                for delta in coalescer.flush() {
                    if let Ok(val) = serde_json::to_value(delta)
                        && sender.send("host.delta", val).ok() != Some(true)
                    {
                        return false;
                    }
                }
                true
            };
            loop {
                let maybe_frame = match coalescer.deadline() {
                    Some(deadline) => tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break,
                        frame = rx.recv() => Some(frame),
                        _ = tokio::time::sleep_until(deadline) => None,
                    },
                    None => tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break,
                        frame = rx.recv() => Some(frame),
                    },
                };
                let frame = match maybe_frame {
                    None => {
                        if !flush_tool_output(&mut coalescer) {
                            break;
                        }
                        continue;
                    }
                    Some(None) => break,
                    Some(Some(frame)) => frame,
                };
                if sender.is_closed() || cancel.is_cancelled() {
                    break;
                }
                match frame {
                    HostFrame::Fact { envelope } => {
                        if !flush_tool_output(&mut coalescer) {
                            break;
                        }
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
                        let emitted = coalescer.push(*delta, tokio::time::Instant::now());
                        let mut send_failed = false;
                        for delta in emitted {
                            if let Ok(val) = serde_json::to_value(delta)
                                && sender.send("host.delta", val).ok() != Some(true)
                            {
                                send_failed = true;
                                break;
                            }
                        }
                        if send_failed {
                            break;
                        }
                    }
                    HostFrame::Response { .. } => {}
                }
            }
            cancel.cancel();
            let replaced = gen_counter.load(std::sync::atomic::Ordering::SeqCst) != my_gen;
            // ~keep 仅非替换断连才通知 UI 触发重连，避免切线程时旧订阅误发 disconnected 干扰新流。
            if !sender.is_closed() && !replaced {
                let _ = sender.send(
                    "host.connection",
                    serde_json::json!({
                        "state": "disconnected",
                        "thread_id": connection_thread_id.as_ref().map(|id| id.as_str()),
                    }),
                );
            }
        });
    });
}

#[cfg(unix)]
fn parse_mermaid_channel(data: &Value) -> xylitol_host::MermaidChannel {
    match data.get("channel").and_then(Value::as_str) {
        Some("ascii") => xylitol_host::MermaidChannel::Ascii,
        Some("svg") => xylitol_host::MermaidChannel::Svg,
        _ => xylitol_host::MermaidChannel::Both,
    }
}

/// 把 `markdown.mermaid` 请求转换为宿主应答：超限源码直接拒绝，渲染失败统一返回空结构由前端回退源码。
#[cfg(all(test, unix))]
fn render_mermaid_host_value(data: &Value) -> Result<Value, String> {
    let source = data
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing source".to_owned())?;
    let width = data
        .get("width")
        .and_then(Value::as_u64)
        .ok_or_else(|| "missing width".to_owned())?;
    let width = usize::try_from(width).unwrap_or(usize::MAX);
    let rendered = xylitol_host::render_mermaid_for(source, width, parse_mermaid_channel(data))?;
    serde_json::to_value(rendered).map_err(|err| format!("serialize mermaid: {err}"))
}

#[cfg(unix)]
async fn render_mermaid_host_value_async(data: &Value) -> Result<Value, String> {
    let source = data
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing source".to_owned())?
        .to_owned();
    let width = data
        .get("width")
        .and_then(Value::as_u64)
        .ok_or_else(|| "missing width".to_owned())?;
    let width = usize::try_from(width).unwrap_or(usize::MAX);
    let rendered =
        xylitol_host::render_mermaid_async(source, width, parse_mermaid_channel(data)).await?;
    serde_json::to_value(rendered).map_err(|err| format!("serialize mermaid: {err}"))
}

/// 通过本机 loopback HTTP 申请 Surface 帧票证，并把相对地址补成本机绝对 URL。
#[cfg(unix)]
async fn request_frame_ticket(lock_path: &Path, data: &Value) -> Result<Value, String> {
    let thread_id = data
        .get("thread_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "missing thread_id".to_owned())?;
    let surface_id = data
        .get("surface_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "missing surface_id".to_owned())?;
    let lock = HostLockInfo::read(lock_path)
        .map_err(|err| format!("read host lock failed: {err}"))?
        .ok_or_else(|| format!("host lock not found at {}", lock_path.display()))?;
    let http_addr = normalize_loopback_http_addr(&lock.http_addr.to_string());
    let url = format!(
        "http://{}/api/surfaces/{}/{}/frame-ticket",
        http_addr,
        percent_encode_segment(thread_id),
        percent_encode_segment(surface_id),
    );
    let client = shared_http_client()?;
    let response = client
        .post(&url)
        .bearer_auth(&lock.token)
        .header(reqwest::header::CACHE_CONTROL, "no-store")
        .send()
        .await
        .map_err(|err| format!("frame ticket request failed: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        return Err(format!("frame ticket failed: {status} {detail}"));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|err| format!("frame ticket response decode failed: {err}"))?;
    let relative = body
        .get("frame_url")
        .and_then(Value::as_str)
        .ok_or_else(|| "frame ticket response missing frame_url".to_owned())?;
    Ok(serde_json::json!({
        "frame_url": format!("http://{}{}", http_addr, relative),
    }))
}

#[cfg(unix)]
fn normalize_loopback_http_addr(addr: &str) -> String {
    if let Some(rest) = addr.strip_prefix("0.0.0.0:") {
        return format!("127.0.0.1:{rest}");
    }
    if let Some(rest) = addr.strip_prefix("[::]:") {
        return format!("[::1]:{rest}");
    }
    addr.to_owned()
}

#[cfg(unix)]
fn shared_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    match CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|err| format!("build http client failed: {err}"))
    }) {
        Ok(client) => Ok(client),
        Err(err) => Err(err.clone()),
    }
}

#[cfg(unix)]
fn local_media_content_type(path: &Path) -> Option<&'static str> {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)?;
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "svg" => Some("image/svg+xml"),
        "avif" => Some("image/avif"),
        "pdf" => Some("application/pdf"),
        _ => None,
    }
}

#[cfg(unix)]
fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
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
            // ~keep 仅允许受控媒体扩展名且内容类型必须与扩展名一致，防止借 cas.put 读取任意本地文件。
            let expected_type = local_media_content_type(&path).ok_or_else(|| {
                format!("invalid local_path `{local_path}`: unsupported media extension")
            })?;
            let normalized_type = content_type
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if normalized_type != expected_type {
                return Err(format!(
                    "invalid content_type `{content_type}` for local_path `{local_path}`: expected `{expected_type}`"
                ));
            }
            let metadata = std::fs::symlink_metadata(&path)
                .map_err(|err| format!("invalid local_path `{local_path}`: {err}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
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
    use super::{
        BridgeDeltaCoalescer, MERMAID_MAX_SOURCE_BYTES, TOOL_OUTPUT_CHUNK_MAX_BYTES,
        TOOL_OUTPUT_OMISSION_MARKER, decode_cas_put, decode_model_switch, decode_thread_attach,
        decode_thread_submit, normalize_loopback_http_addr, percent_encode_segment,
        render_mermaid_host_value, request_frame_ticket,
    };
    use axum::{Json, Router, extract::Path, http::HeaderMap, routing::post};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use xylitol_host::{HostLockInfo, HostRequest};
    use xylitol_sdk::{
        CasRef, CorrelationId, EphemeralDelta, OutputStream, SessionId, ThreadId, ToolCallId,
    };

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
    fn decode_cas_put_rejects_unsupported_or_mismatched_local_media() {
        let dir = tempfile::TempDir::new().unwrap();
        let text_path = dir.path().join("secret.txt");
        std::fs::write(&text_path, b"top-secret").unwrap();
        let unsupported = decode_cas_put(&json!({
            "local_path": text_path.to_string_lossy(),
            "content_type": "text/plain",
        }))
        .expect_err("unsupported extension rejected");
        assert!(unsupported.contains("unsupported media extension"));

        let image_path = dir.path().join("pixel.png");
        std::fs::write(&image_path, b"png").unwrap();
        let mismatch = decode_cas_put(&json!({
            "local_path": image_path.to_string_lossy(),
            "content_type": "application/pdf",
        }))
        .expect_err("content type mismatch rejected");
        assert!(mismatch.contains("expected `image/png`"));
    }

    #[test]
    fn loopback_http_addr_normalizes_unspecified_bindings() {
        assert_eq!(
            normalize_loopback_http_addr("0.0.0.0:43120"),
            "127.0.0.1:43120"
        );
        assert_eq!(normalize_loopback_http_addr("[::]:43120"), "[::1]:43120");
        assert_eq!(
            normalize_loopback_http_addr("127.0.0.1:43120"),
            "127.0.0.1:43120"
        );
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

    #[test]
    fn markdown_mermaid_returns_lines_for_valid_and_cjk_flowchart() {
        let rendered = render_mermaid_host_value(&json!({
            "source": "flowchart LR\n  A[请求入口] --> B[模型路由]",
            "width": 80,
        }))
        .expect("render valid cjk flowchart");
        let lines = rendered["lines"].as_array().expect("lines array");
        assert!(!lines.is_empty());
        let joined = lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("请求入口"));
        assert!(joined.contains("模型路由"));
    }

    #[test]
    fn markdown_mermaid_degrades_invalid_input_and_zero_width_to_null() {
        let invalid = render_mermaid_host_value(&json!({
            "source": "not a diagram",
            "width": 80,
        }))
        .expect("invalid input still resolves");
        assert!(invalid["lines"].is_null());

        let zero = render_mermaid_host_value(&json!({
            "source": "flowchart LR\n  Alpha --> Beta",
            "width": 0,
        }))
        .expect("zero width still resolves");
        assert!(zero["lines"].is_null());
    }

    #[test]
    fn markdown_mermaid_rejects_source_over_32_kib() {
        let source = format!("flowchart LR\n{}", "A --> B\n".repeat(5000));
        assert!(source.len() > MERMAID_MAX_SOURCE_BYTES);
        let error = render_mermaid_host_value(&json!({
            "source": source,
            "width": 80,
        }))
        .expect_err("oversized source rejected");
        assert!(error.contains("exceeds"));
    }

    #[test]
    fn markdown_mermaid_degrades_malformed_inputs_without_abort() {
        for source in [
            "",
            "not a diagram",
            "flowchart LR\n  A -->",
            "graph TD\n  A[unclosed",
            "sequenceDiagram\n  Alice->>",
            "\0\0\0",
        ] {
            let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                render_mermaid_host_value(&json!({
                    "source": source,
                    "width": 80,
                }))
            }))
            .expect("merman panic must not escape the host boundary");
            let value = rendered.expect("malformed source still resolves");
            assert!(value.get("lines").is_some());
        }
    }

    #[test]
    fn decode_cas_put_rejects_symlink_local_media() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let secret = dir.path().join("secret.txt");
        std::fs::write(&secret, b"top-secret").expect("write secret");
        let link = dir.path().join("fake.png");
        std::os::unix::fs::symlink(&secret, &link).expect("create symlink");
        let err = decode_cas_put(&json!({
            "local_path": link.to_string_lossy(),
            "content_type": "image/png",
        }))
        .expect_err("symlink must be rejected even with whitelisted extension");
        assert!(err.contains("not a regular file"));
    }

    #[test]
    fn percent_encode_segment_escapes_path_separators() {
        assert_eq!(percent_encode_segment("thr_1"), "thr_1");
        assert_eq!(percent_encode_segment("a/b c"), "a%2Fb%20c");
    }

    #[test]
    fn bridge_delta_coalescer_merges_tool_chunks_and_preserves_order() {
        let thread_id = ThreadId::from("thr_1");
        let correlation_id = CorrelationId::from("corr_1");
        let tool_call_id = ToolCallId::from("tc_1");
        let tool_chunk = |chunk: &str, offset_bytes: u64| EphemeralDelta::ToolOutputChunk {
            thread_id: thread_id.clone(),
            correlation_id: correlation_id.clone(),
            tool_call_id: tool_call_id.clone(),
            stream: OutputStream::Stdout,
            chunk: chunk.to_owned(),
            offset_bytes,
        };
        let mut coalescer = BridgeDeltaCoalescer::new();
        let now = tokio::time::Instant::now();
        assert!(coalescer.push(tool_chunk("ha", 0), now).is_empty());
        assert!(coalescer.push(tool_chunk("llo", 2), now).is_empty());
        let flushed = coalescer.flush();
        assert_eq!(flushed.len(), 1);
        match &flushed[0] {
            EphemeralDelta::ToolOutputChunk { chunk, .. } => assert_eq!(chunk, "hallo"),
            other => panic!("unexpected delta: {other:?}"),
        }

        assert!(coalescer.push(tool_chunk("tail", 5), now).is_empty());
        let heartbeat = EphemeralDelta::TaskHeartbeat {
            thread_id: thread_id.clone(),
            correlation_id: correlation_id.clone(),
            phase: "tool".into(),
            elapsed_ms: 1,
            rss_bytes: None,
        };
        let emitted = coalescer.push(heartbeat, now);
        assert_eq!(emitted.len(), 2);
        assert!(matches!(emitted[0], EphemeralDelta::ToolOutputChunk { .. }));
        assert!(matches!(emitted[1], EphemeralDelta::TaskHeartbeat { .. }));
    }

    #[test]
    fn bridge_delta_coalescer_caps_oversized_window() {
        let mut coalescer = BridgeDeltaCoalescer::new();
        let now = tokio::time::Instant::now();
        let big = format!(
            "{}{}",
            "b".repeat(TOOL_OUTPUT_CHUNK_MAX_BYTES),
            "BRIDGE_TAIL"
        );
        let delta = EphemeralDelta::ToolOutputChunk {
            thread_id: ThreadId::from("thr_1"),
            correlation_id: CorrelationId::from("corr_1"),
            tool_call_id: ToolCallId::from("tc_1"),
            stream: OutputStream::Stdout,
            chunk: big,
            offset_bytes: 0,
        };
        assert!(coalescer.push(delta, now).is_empty());
        let flushed = coalescer.flush();
        assert_eq!(flushed.len(), 1);
        match &flushed[0] {
            EphemeralDelta::ToolOutputChunk { chunk, .. } => {
                assert!(chunk.len() <= TOOL_OUTPUT_CHUNK_MAX_BYTES);
                assert!(chunk.starts_with(TOOL_OUTPUT_OMISSION_MARKER));
                assert!(chunk.ends_with("BRIDGE_TAIL"));
            }
            other => panic!("unexpected delta: {other:?}"),
        }
    }

    #[tokio::test]
    async fn frame_ticket_posts_with_bearer_and_returns_absolute_url() {
        let seen: Arc<Mutex<Option<(String, String, String)>>> = Arc::new(Mutex::new(None));
        let seen_for_route = Arc::clone(&seen);
        let app = Router::new().route(
            "/api/surfaces/{thread_id}/{surface_id}/frame-ticket",
            post(
                move |Path((thread_id, surface_id)): Path<(String, String)>, headers: HeaderMap| {
                    let seen = Arc::clone(&seen_for_route);
                    async move {
                        let authorization = headers
                            .get("authorization")
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or_default()
                            .to_owned();
                        *seen.lock().expect("record frame ticket request") =
                            Some((thread_id.clone(), surface_id.clone(), authorization));
                        Json(json!({
                            "frame_url": format!(
                                "/api/surfaces/{thread_id}/{surface_id}/frame?ticket=t_test"
                            ),
                        }))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback http");
        let addr = listener.local_addr().expect("listener addr");
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test host");
        });

        let dir = tempfile::TempDir::new().expect("tempdir");
        let uds = dir.path().join("host.sock");
        let lock_path = dir.path().join("host.lock.json");
        HostLockInfo {
            pid: std::process::id(),
            uds_path: uds,
            http_addr: addr,
            token: "xtok_test".to_owned(),
        }
        .write_atomic(&lock_path)
        .expect("write host lock");

        let value = request_frame_ticket(
            &lock_path,
            &json!({ "thread_id": "thr_1", "surface_id": "surf_1" }),
        )
        .await
        .expect("request frame ticket");
        assert_eq!(
            value["frame_url"],
            format!("http://{addr}/api/surfaces/thr_1/surf_1/frame?ticket=t_test")
        );
        let requested = seen
            .lock()
            .expect("read frame ticket request")
            .clone()
            .expect("frame ticket request observed");
        assert_eq!(requested.0, "thr_1");
        assert_eq!(requested.1, "surf_1");
        assert_eq!(requested.2, "Bearer xtok_test");
        server.abort();
    }
}
