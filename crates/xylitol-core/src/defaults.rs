//! V1 零开销默认实现：`AutoAllowGate`、`DirectLocalExecutor`、`DefaultHookRunner` 与最小投影器。

use async_trait::async_trait;
use futures_util::stream;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_sdk::*;

/// 取消或超时回收进程组后，等待 stdout/stderr 读到 EOF 的兜底上限。
pub const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

/// 通用唤醒前复核逻辑（供 `AutoAllowGate` 与未来交互/外部策略门复用）。
pub fn default_verify_resume(
    pending: &PendingDecisionProjection,
    outcome: &DecisionOutcome,
    current_policy_hash: &str,
    now_ms: i64,
    budget_remaining: bool,
) -> ResumeVerification {
    if now_ms > pending.expires_at_ms {
        return ResumeVerification::Expired;
    }
    match outcome {
        DecisionOutcome::Denied => ResumeVerification::Denied {
            reason: "decision denied by actor".into(),
        },
        DecisionOutcome::Expired => ResumeVerification::Expired,
        DecisionOutcome::Invalidated { .. } => ResumeVerification::Denied {
            reason: "decision invalidated".into(),
        },
        DecisionOutcome::RecoveryResolved { resolution } => ResumeVerification::RecoveryResolved {
            resolution: resolution.clone(),
        },
        DecisionOutcome::Approved { grant } => {
            if current_policy_hash != pending.policy_hash {
                return ResumeVerification::PolicyChanged {
                    expected: pending.policy_hash.clone(),
                    actual: current_policy_hash.to_owned(),
                };
            }
            if !budget_remaining {
                return ResumeVerification::BudgetExhausted;
            }
            ResumeVerification::Approved {
                grant: grant.clone(),
            }
        }
    }
}

/// V1 默认零开销自动放行 `[[DecisionGate]]`（裸奔优先，不要求用户交互）。
#[derive(Debug, Clone)]
pub struct AutoAllowGate {
    policy_hash: String,
}

impl Default for AutoAllowGate {
    fn default() -> Self {
        Self::new("v1-auto-allow-default")
    }
}

impl AutoAllowGate {
    /// 以指定策略标识构造 `AutoAllowGate`。
    pub fn new(policy_label: &str) -> Self {
        let policy_hash = blake3::hash(policy_label.as_bytes()).to_hex().to_string();
        Self { policy_hash }
    }
}

#[async_trait]
impl DecisionGate for AutoAllowGate {
    async fn current_policy_hash(&self, _thread_id: &ThreadId) -> Result<String, GateError> {
        Ok(self.policy_hash.clone())
    }

    async fn evaluate(&self, _req: GateRequest) -> Result<GateVerdict, GateError> {
        Ok(GateVerdict::Allow {
            policy_hash: self.policy_hash.clone(),
        })
    }

    async fn verify_resume(
        &self,
        pending: &PendingDecisionProjection,
        outcome: &DecisionOutcome,
        current_policy_hash: &str,
        now_ms: i64,
        budget_remaining: bool,
    ) -> Result<ResumeVerification, GateError> {
        Ok(default_verify_resume(
            pending,
            outcome,
            current_policy_hash,
            now_ms,
            budget_remaining,
        ))
    }
}

/// V1 默认直通 `ExecDriver`：本地直接执行、Unix `setsid()` 独立进程组、协作取消全组强杀与 64 KiB 溢写。
pub struct DirectLocalExecutor {
    cas: Arc<dyn CasStore>,
    cancel_grace: Duration,
    pipe_drain_timeout: Duration,
}

impl DirectLocalExecutor {
    /// 构造默认直通执行驱动。
    pub fn new(cas: Arc<dyn CasStore>) -> Self {
        Self {
            cas,
            cancel_grace: Duration::from_millis(1_500),
            pipe_drain_timeout: PIPE_DRAIN_TIMEOUT,
        }
    }

    /// 自定义取消后从 `SIGTERM` 升级至 `SIGKILL` 的优雅等待窗口（便于测试加速）。
    pub fn with_cancel_grace(mut self, grace: Duration) -> Self {
        self.cancel_grace = grace;
        self
    }

    /// 自定义进程组回收后等待管道读线程收口的兜底超时。
    pub fn with_pipe_drain_timeout(mut self, timeout: Duration) -> Self {
        self.pipe_drain_timeout = timeout;
        self
    }
}

#[async_trait]
impl ExecDriver for DirectLocalExecutor {
    async fn resolve_project_root(
        &self,
        _thread_id: &ThreadId,
        project_root: &Path,
    ) -> Result<PathBuf, ExecDriverError> {
        Ok(project_root.to_path_buf())
    }

    async fn commit_workspace(
        &self,
        _req: WorkspaceCommitRequest,
    ) -> Result<WorkspaceCommitOutcome, ExecDriverError> {
        Ok(WorkspaceCommitOutcome::NoOp)
    }

    async fn execute(
        &self,
        req: ExecRequest,
        delta_tx: mpsc::Sender<EphemeralExecDelta>,
        cancel: CancellationToken,
    ) -> Result<ExecOutcome, ExecDriverError> {
        let started = Instant::now();
        let mut cmd = match &req.command {
            CommandSpec::Argv { program, args } => {
                let mut c = Command::new(program);
                c.args(args);
                c
            }
            CommandSpec::Shell { script } => {
                let mut c = Command::new("bash");
                c.arg("-c").arg(script);
                c
            }
        };

        cmd.current_dir(&req.cwd)
            .envs(&req.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(unix)]
        {
            // ~keep 子进程独立成会话与进程组组长（pgid == pid），保证取消时可 killpg 整棵子孙进程树。
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    #[cfg(target_os = "linux")]
                    {
                        let _ = libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    }
                    Ok(())
                });
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| ExecDriverError::Process(format!("spawn failed: {e}")))?;

        let child_pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (chunk_tx, chunk_rx) = mpsc::channel::<Vec<u8>>(32);
        let spool_task = tokio::spawn(spool_output_bounded(Arc::clone(&self.cas), chunk_rx));

        let mut out_task = tokio::spawn(drain_pipe(
            stdout,
            OutputStream::Stdout,
            delta_tx.clone(),
            chunk_tx.clone(),
        ));
        let mut err_task =
            tokio::spawn(drain_pipe(stderr, OutputStream::Stderr, delta_tx, chunk_tx));

        let mut aborted = false;
        let mut timed_out = false;
        let exit_status = tokio::select! {
            status = child.wait() => {
                Some(status.map_err(|e| ExecDriverError::Process(e.to_string()))?)
            }
            _ = cancel.cancelled() => {
                aborted = true;
                reap_process_group(&mut child, child_pid, self.cancel_grace).await?;
                None
            }
            _ = tokio::time::sleep(req.timeout) => {
                aborted = true;
                timed_out = true;
                reap_process_group(&mut child, child_pid, self.cancel_grace).await?;
                None
            }
        };

        // ~keep 逃逸进程组仍占住管道写端时，有界等待后中止读任务并立即按 Aborted 收口，避免 cancel_turn 永久挂起。
        let drained = tokio::time::timeout(self.pipe_drain_timeout, async {
            let _ = (&mut out_task).await;
            let _ = (&mut err_task).await;
        })
        .await;
        if drained.is_err() {
            #[cfg(unix)]
            if let Some(pid) = child_pid {
                // ~keep 管道仍被逃逸进程组占住时补发 SIGKILL，避免脱离会话的子孙继续持有写端。
                unsafe {
                    let _ = libc::killpg(pid as libc::pid_t, libc::SIGKILL);
                }
            }
            out_task.abort();
            err_task.abort();
            aborted = true;
        }

        let (inline_or_preview, spill) = spool_task
            .await
            .map_err(|e| ExecDriverError::Spill(e.to_string()))??;

        let receipt = ExecReceipt {
            exit_code: exit_status.and_then(|s| s.code()),
            inline_or_preview,
            spill,
            duration_ms: started.elapsed().as_millis() as u64,
            timed_out,
        };

        if aborted {
            Ok(ExecOutcome::Aborted(receipt))
        } else {
            Ok(ExecOutcome::Completed(receipt))
        }
    }

    async fn inspect(
        &self,
        _idempotency_key: &IdempotencyKey,
    ) -> Result<ExecInspectState, ExecDriverError> {
        Ok(ExecInspectState::Unknown)
    }

    async fn apply_grant(&self, _grant: DecisionGrant) -> Result<(), ExecDriverError> {
        Ok(())
    }

    async fn open_spill_stream(
        &self,
        spill: &OutputSpill,
    ) -> Result<ByteChunkStream, ExecDriverError> {
        match spill {
            OutputSpill::LocalTempFile { path, .. } => {
                let path = path.clone();
                let bytes = tokio::task::spawn_blocking(move || {
                    let mut f = File::open(&path)?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf)?;
                    Ok::<Vec<u8>, std::io::Error>(buf)
                })
                .await
                .map_err(|e| ExecDriverError::Spill(e.to_string()))?
                .map_err(|e| ExecDriverError::Spill(e.to_string()))?;
                Ok(Box::pin(stream::iter(vec![Ok(bytes)])))
            }
            OutputSpill::CasRef(cas_ref) => {
                let bytes = self
                    .cas
                    .get_bytes(&cas_ref.blake3)
                    .await
                    .map_err(|e| ExecDriverError::Spill(e.to_string()))?
                    .ok_or_else(|| {
                        ExecDriverError::Spill(format!("cas blob {} missing", cas_ref.blake3))
                    })?;
                Ok(Box::pin(stream::iter(vec![Ok(bytes)])))
            }
            OutputSpill::RemoteHandle { handle_id, .. } => Err(ExecDriverError::Spill(format!(
                "DirectLocalExecutor does not support remote spill handle `{handle_id}`"
            ))),
        }
    }
}

async fn drain_pipe<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    stream_kind: OutputStream,
    delta_tx: mpsc::Sender<EphemeralExecDelta>,
    spool_tx: mpsc::Sender<Vec<u8>>,
) {
    let Some(mut reader) = pipe else {
        return;
    };
    let mut buf = [0u8; 4096];
    let mut offset: u64 = 0;
    while let Ok(n) = reader.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let slice = &buf[..n];
        let chunk = String::from_utf8_lossy(slice).into_owned();
        let _ = delta_tx.try_send(EphemeralExecDelta {
            stream: stream_kind,
            chunk,
            offset_bytes: offset,
        });
        if spool_tx.send(slice.to_vec()).await.is_err() {
            break;
        }
        offset += n as u64;
    }
}

// ~keep 内存有界流式溢写：<= 64 KiB 驻留内存直返；一旦越过阈值即经 CasStore::put_stream 实时流式落盘，杜绝大日志 OOM。
async fn spool_output_bounded(
    cas: Arc<dyn CasStore>,
    mut chunk_rx: mpsc::Receiver<Vec<u8>>,
) -> Result<(String, Option<OutputSpill>), ExecDriverError> {
    let mut inline_buf = Vec::new();
    let mut cas_stream_tx: Option<mpsc::Sender<Result<Vec<u8>, ExecDriverError>>> = None;
    let mut cas_task: Option<tokio::task::JoinHandle<Result<CasRef, StorageError>>> = None;

    while let Some(chunk) = chunk_rx.recv().await {
        if chunk.is_empty() {
            continue;
        }
        if let Some(ref tx) = cas_stream_tx {
            if tx.send(Ok(chunk)).await.is_err() {
                break;
            }
        } else if inline_buf.len() + chunk.len() <= CAS_INLINE_THRESHOLD_BYTES {
            inline_buf.extend_from_slice(&chunk);
        } else {
            let (tx, rx) = mpsc::channel::<Result<Vec<u8>, ExecDriverError>>(32);
            let byte_stream: ByteChunkStream = Box::pin(stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|item| (item, rx))
            }));
            let cas_clone = Arc::clone(&cas);
            let handle =
                tokio::spawn(async move { cas_clone.put_stream(byte_stream, "text/plain").await });
            let initial = std::mem::take(&mut inline_buf);
            if !initial.is_empty() {
                let _ = tx.send(Ok(initial)).await;
            }
            let _ = tx.send(Ok(chunk)).await;
            cas_stream_tx = Some(tx);
            cas_task = Some(handle);
        }
    }

    drop(cas_stream_tx);
    if let Some(handle) = cas_task {
        let cas_ref = handle
            .await
            .map_err(|e| ExecDriverError::Spill(e.to_string()))?
            .map_err(|e| ExecDriverError::Spill(e.to_string()))?;
        Ok((cas_ref.preview.clone(), Some(OutputSpill::CasRef(cas_ref))))
    } else {
        Ok((String::from_utf8_lossy(&inline_buf).into_owned(), None))
    }
}

async fn reap_process_group(
    child: &mut tokio::process::Child,
    child_pid: Option<u32>,
    grace: Duration,
) -> Result<(), ExecDriverError> {
    #[cfg(unix)]
    if let Some(pid) = child_pid {
        let pgid = pid as libc::pid_t;
        // ~keep 先向整个进程组发送 SIGTERM 给予优雅退出机会，超时后升级 SIGKILL 清扫全部子孙进程。
        unsafe {
            let _ = libc::killpg(pgid, libc::SIGTERM);
        }
        let waited = tokio::time::timeout(grace, child.wait()).await;
        if waited.is_err() {
            unsafe {
                let _ = libc::killpg(pgid, libc::SIGKILL);
            }
            let _ = child.wait().await;
        }
        return Ok(());
    }

    let _ = child.kill().await;
    let _ = child.wait().await;
    Ok(())
}

/// 将 `ExecReceipt` 的大输出溢写统一落盘至 `CasStore`（兼容本地零拷贝与远端流式句柄）。
pub async fn materialize_exec_output(
    exec_driver: &Arc<dyn ExecDriver>,
    cas: &Arc<dyn CasStore>,
    receipt: &ExecReceipt,
) -> Result<PayloadOrCas, CoreError> {
    match &receipt.spill {
        None => Ok(PayloadOrCas::try_inline(receipt.inline_or_preview.clone())?),
        Some(OutputSpill::CasRef(cas_ref)) => Ok(PayloadOrCas::Cas(cas_ref.clone())),
        Some(OutputSpill::LocalTempFile {
            path,
            blake3,
            already_zstd,
            ..
        }) => {
            let cas_ref = cas
                .adopt_local_temp_file(path, blake3, *already_zstd, "text/plain")
                .await?;
            Ok(PayloadOrCas::Cas(cas_ref))
        }
        Some(spill @ OutputSpill::RemoteHandle { .. }) => {
            let stream = exec_driver.open_spill_stream(spill).await?;
            let cas_ref = cas.put_stream(stream, "text/plain").await?;
            Ok(PayloadOrCas::Cas(cas_ref))
        }
    }
}

/// V1 默认用户声明式外部 `HookRunner`：经 `ExecDriver` 执行，自动继承进程组取消与 CAS 溢写。
pub struct DefaultHookRunner {
    exec_driver: Arc<dyn ExecDriver>,
    cas: Arc<dyn CasStore>,
}

impl DefaultHookRunner {
    /// 构造默认外部钩子执行器。
    pub fn new(exec_driver: Arc<dyn ExecDriver>, cas: Arc<dyn CasStore>) -> Self {
        Self { exec_driver, cas }
    }
}

#[async_trait]
impl HookRunner for DefaultHookRunner {
    async fn run_hook(
        &self,
        spec: &HookSpec,
        thread_id: &ThreadId,
        project_root: &Path,
        trace_ctx: TraceContext,
        env_extra: BTreeMap<String, String>,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        cancel: CancellationToken,
    ) -> Result<HookResult, HookError> {
        let effective_root = self
            .exec_driver
            .resolve_project_root(thread_id, project_root)
            .await
            .map_err(|e| HookError::Failed {
                hook_id: spec.id.clone(),
                message: e.to_string(),
            })?;

        let (exec_delta_tx, _exec_delta_rx) = mpsc::channel(64);
        let req = ExecRequest {
            idempotency_key: IdempotencyKey::from(format!(
                "hook:{}:{}",
                spec.id,
                uuid::Uuid::now_v7()
            )),
            thread_id: thread_id.clone(),
            project_root: effective_root.clone(),
            command: CommandSpec::Shell {
                script: spec.command.clone(),
            },
            cwd: effective_root,
            env: env_extra,
            timeout: Duration::from_millis(spec.timeout_ms),
            trace_ctx,
        };

        let outcome = self
            .exec_driver
            .execute(req, exec_delta_tx, cancel)
            .await
            .map_err(|e| HookError::Failed {
                hook_id: spec.id.clone(),
                message: e.to_string(),
            })?;

        let (receipt, aborted) = match outcome {
            ExecOutcome::Completed(r) => (r, false),
            ExecOutcome::Aborted(r) => (r, true),
            ExecOutcome::NeedsDecision(esc) => {
                return Err(HookError::Failed {
                    hook_id: spec.id.clone(),
                    message: format!("hook requires decision {}", esc.decision_token),
                });
            }
        };

        let output = materialize_exec_output(&self.exec_driver, &self.cas, &receipt)
            .await
            .map_err(|e| HookError::Failed {
                hook_id: spec.id.clone(),
                message: e.to_string(),
            })?;

        let succeeded = !aborted && receipt.exit_code == Some(0);
        Ok(HookResult {
            hook_id: spec.id.clone(),
            succeeded,
            exit_code: receipt.exit_code,
            output,
            duration_ms: receipt.duration_ms,
        })
    }
}

/// 极简默认纯函数投影器：提供最小可用投影与测试底座。
#[derive(Debug, Default, Clone)]
pub struct MinimalContextProjector;

#[async_trait]
impl ContextProjector for MinimalContextProjector {
    async fn project(
        &self,
        _thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        _config: &HarnessConfigSnapshot,
        manifest: &ToolManifestSnapshot,
        _meter: &ResourceMeter,
    ) -> Result<LlmRequest, CoreError> {
        let mut messages = Vec::new();
        for env in facts {
            if env.thread_seq < epoch.start_seq {
                continue;
            }
            if let Some(end_seq) = epoch.end_seq
                && env.thread_seq > end_seq
            {
                continue;
            }
            match &env.payload {
                Fact::UserInputAccepted {
                    content,
                    attachments,
                    ..
                } => {
                    messages.push(ProviderMessage::User {
                        content: content.text_or_preview().to_owned(),
                        attachments: attachments.clone(),
                    });
                }
                Fact::LlmCallCommitted {
                    assistant_text,
                    tool_calls,
                    ..
                } => {
                    messages.push(ProviderMessage::Assistant {
                        content: assistant_text.text_or_preview().to_owned(),
                        tool_calls: tool_calls
                            .iter()
                            .map(|tc| ProviderToolCall {
                                tool_call_id: tc.tool_call_id.clone(),
                                wire_name: tc.wire_name.clone(),
                                arguments_json: tc.arguments.text_or_preview().to_owned(),
                            })
                            .collect(),
                    });
                }
                Fact::ToolCallCompleted {
                    tool_call_id,
                    wire_name,
                    is_error,
                    output,
                    ..
                } => {
                    messages.push(ProviderMessage::ToolResult {
                        tool_call_id: tool_call_id.clone(),
                        wire_name: wire_name.clone(),
                        is_error: *is_error,
                        content: output.text_or_preview().to_owned(),
                    });
                }
                Fact::ToolCallAborted {
                    tool_call_id,
                    wire_name,
                    reason,
                    partial_output,
                    ..
                } => {
                    let body = partial_output
                        .as_ref()
                        .map(|p| format!("aborted ({reason:?}): {}", p.text_or_preview()))
                        .unwrap_or_else(|| format!("aborted ({reason:?})"));
                    messages.push(ProviderMessage::ToolResult {
                        tool_call_id: tool_call_id.clone(),
                        wire_name: wire_name.clone(),
                        is_error: true,
                        content: body,
                    });
                }
                Fact::ExtensionFact {
                    namespace,
                    ext_type,
                    data,
                    ..
                } if namespace == "hook" => {
                    messages.push(ProviderMessage::ReadOnlyHistoricalFact {
                        label: format!("hook:{ext_type}"),
                        body: data.to_string(),
                    });
                }
                Fact::ExtensionFact {
                    namespace,
                    ext_type,
                    data,
                    ..
                } if namespace == "context.delta" => {
                    messages.push(ProviderMessage::ReadOnlyHistoricalFact {
                        label: format!("context.delta:{ext_type}"),
                        body: data.to_string(),
                    });
                }
                _ => {}
            }
        }

        let mut system_blocks = Vec::new();
        if !epoch.rollup.goal.is_empty() {
            system_blocks.push(format!("Goal: {}", epoch.rollup.goal));
        }
        let valid_verifications: Vec<String> = epoch
            .rollup
            .verifications
            .iter()
            .filter(|v| matches!(v.status, VerificationStatus::Valid))
            .map(|v| format!("[valid] {}: {}", v.command_or_source, v.summary))
            .collect();
        if !valid_verifications.is_empty() {
            system_blocks.push(valid_verifications.join("\n"));
        }

        Ok(LlmRequest {
            fingerprint: CachePrefixFingerprint {
                model_id: epoch.model_id.clone(),
                manifest: epoch.manifest.clone(),
            },
            system_blocks,
            messages,
            tools: manifest.tools.clone(),
            max_output_tokens: None,
            temperature: None,
            provider_options: BTreeMap::new(),
            immutable_prefix_messages: None,
        })
    }
}
