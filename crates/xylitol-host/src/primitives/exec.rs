//! `host.exec` 原语：经 `ExecDriver` 边界执行命令并转发实时输出。

use super::path_guard::resolve_read_path;
use super::{HostPrimitives, PrimitiveContext, PrimitiveError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use xylitol_sdk::{
    CasRef, CommandSpec, CorrelationId, EphemeralDelta, EphemeralExecDelta, ExecOutcome,
    ExecReceipt, ExecRequest, OutputSpill, OutputStream, ThreadId, ToolCallId, TraceContext,
};

/// `ToolOutputChunk` 瞬态增量的合并时间窗。
pub const TOOL_OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(50);
/// 单个合并窗内允许转发的最大 UTF-8 字节数。
pub const TOOL_OUTPUT_CHUNK_MAX_BYTES: usize = 8 * 1024;
/// 超限丢弃前缀时写入的省略标记。
pub const TOOL_OUTPUT_OMISSION_MARKER: &str = "[tool output omitted]\n";

fn retain_tail_bytes(text: &mut String, max_bytes: usize) -> usize {
    if text.len() <= max_bytes {
        return 0;
    }
    let mut start = text.len() - max_bytes;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    text.drain(..start);
    start
}

struct PendingToolOutput {
    thread_id: ThreadId,
    correlation_id: CorrelationId,
    tool_call_id: ToolCallId,
    stream: OutputStream,
    text: String,
    start_offset: u64,
    end_offset: u64,
    omitted_bytes: u64,
}

/// 按时间窗合并 `ToolOutputChunk` 并限制单窗字节数；超限仅保留尾部窗口并标记省略。
///
/// 该缓冲只服务 `[[EphemeralDelta]]`，背压满时由调用方 `try_send` 丢弃，不阻塞执行。
pub struct ToolOutputCoalescer {
    window: Duration,
    max_bytes: usize,
    pending: Vec<PendingToolOutput>,
    deadline: Option<Instant>,
}

impl ToolOutputCoalescer {
    pub fn new(window: Duration, max_bytes: usize) -> Self {
        Self {
            window,
            max_bytes,
            pending: Vec::new(),
            deadline: None,
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn is_due(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        tool_call_id: ToolCallId,
        stream: OutputStream,
        chunk: String,
        offset_bytes: u64,
        now: Instant,
    ) {
        if chunk.is_empty() {
            return;
        }
        if self.deadline.is_none() {
            self.deadline = Some(now + self.window);
        }
        let end_offset = offset_bytes.saturating_add(chunk.len() as u64);
        let max_bytes = self.max_bytes;
        if let Some(entry) = self.pending.iter_mut().find(|entry| {
            entry.thread_id == thread_id
                && entry.correlation_id == correlation_id
                && entry.tool_call_id == tool_call_id
                && entry.stream == stream
        }) {
            entry.text.push_str(&chunk);
            entry.end_offset = end_offset;
            let dropped = retain_tail_bytes(&mut entry.text, max_bytes);
            entry.omitted_bytes += dropped as u64;
            return;
        }
        let mut text = chunk;
        let dropped = retain_tail_bytes(&mut text, max_bytes);
        self.pending.push(PendingToolOutput {
            thread_id,
            correlation_id,
            tool_call_id,
            stream,
            text,
            start_offset: offset_bytes,
            end_offset,
            omitted_bytes: dropped as u64,
        });
    }

    pub fn flush(&mut self) -> Vec<EphemeralDelta> {
        let mut out = Vec::with_capacity(self.pending.len());
        for entry in self.pending.drain(..) {
            let mut text = entry.text;
            let mut omitted = entry.omitted_bytes;
            let mut retained_len = text.len();
            if omitted > 0 {
                if self.max_bytes >= TOOL_OUTPUT_OMISSION_MARKER.len() {
                    let budget = self.max_bytes - TOOL_OUTPUT_OMISSION_MARKER.len();
                    let dropped = retain_tail_bytes(&mut text, budget);
                    omitted += dropped as u64;
                    retained_len = text.len();
                    text = format!("{TOOL_OUTPUT_OMISSION_MARKER}{text}");
                } else {
                    let dropped = retain_tail_bytes(&mut text, self.max_bytes);
                    omitted += dropped as u64;
                    retained_len = 0;
                    text.clear();
                }
            }
            let offset_bytes = if omitted > 0 {
                entry.end_offset.saturating_sub(retained_len as u64)
            } else {
                entry.start_offset
            };
            out.push(EphemeralDelta::ToolOutputChunk {
                thread_id: entry.thread_id,
                correlation_id: entry.correlation_id,
                tool_call_id: entry.tool_call_id,
                stream: entry.stream,
                chunk: text,
                offset_bytes,
            });
        }
        self.deadline = None;
        out
    }
}

/// `host.exec` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct ExecArgs {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// `host.exec` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecResult {
    pub exit_code: Option<i32>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_ref: Option<CasRef>,
    pub truncated: bool,
    pub duration_ms: u64,
    pub timed_out: bool,
}

impl HostPrimitives {
    /// 在项目根内执行命令；`cwd` 先经路径守卫校验，幂等键派生为 `"{parent}:sub:{seq}"`。
    pub async fn exec(
        &self,
        ctx: &PrimitiveContext,
        args: ExecArgs,
    ) -> Result<ExecResult, PrimitiveError> {
        if ctx.cancel.is_cancelled() {
            return Err(PrimitiveError::Cancelled);
        }
        let command = match (args.argv, args.command) {
            (Some(argv), _) => {
                let mut iter = argv.into_iter();
                let program = iter
                    .next()
                    .filter(|program| !program.is_empty())
                    .ok_or_else(|| {
                        PrimitiveError::InvalidArgument("argv must contain a program name".into())
                    })?;
                CommandSpec::Argv {
                    program,
                    args: iter.collect(),
                }
            }
            (None, Some(script)) if !script.trim().is_empty() => CommandSpec::Shell { script },
            _ => {
                return Err(PrimitiveError::InvalidArgument(
                    "exec requires a non-empty `argv` or `command`".into(),
                ));
            }
        };
        let cwd_raw = args.cwd.unwrap_or_else(|| ".".into());
        let cwd = resolve_read_path(&ctx.effective_project_root, &cwd_raw)?;
        let metadata = fs::metadata(&cwd)
            .map_err(|error| PrimitiveError::Io(format!("stat cwd `{cwd_raw}`: {error}")))?;
        if !metadata.is_dir() {
            return Err(PrimitiveError::InvalidArgument(format!(
                "cwd `{cwd_raw}` is not a directory"
            )));
        }
        let timeout_ms = args
            .timeout_ms
            .unwrap_or(self.limits.exec_default_timeout_ms)
            .clamp(1, self.limits.exec_max_timeout_ms);
        let request = ExecRequest {
            idempotency_key: ctx.next_sub_idempotency_key(),
            thread_id: ctx.thread_id.clone(),
            project_root: ctx.effective_project_root.clone(),
            command,
            cwd,
            env: args.env.unwrap_or_default(),
            timeout: Duration::from_millis(timeout_ms),
            trace_ctx: TraceContext {
                correlation_id: ctx.correlation_id.clone(),
                causation_id: None,
            },
        };
        let (exec_delta_tx, mut exec_delta_rx) = mpsc::channel::<EphemeralExecDelta>(64);
        let (delta_tx, thread_id) = (ctx.delta_tx.clone(), ctx.thread_id.clone());
        let (correlation_id, tool_call_id) = (ctx.correlation_id.clone(), ctx.tool_call_id.clone());
        let forwarder = tokio::spawn(async move {
            let mut coalescer =
                ToolOutputCoalescer::new(TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_CHUNK_MAX_BYTES);
            loop {
                let next = match coalescer.deadline() {
                    Some(deadline) => tokio::select! {
                        biased;
                        delta = exec_delta_rx.recv() => Some(delta),
                        _ = tokio::time::sleep_until(deadline) => None,
                    },
                    None => Some(exec_delta_rx.recv().await),
                };
                match next {
                    Some(Some(delta)) => {
                        let now = Instant::now();
                        if coalescer.is_due(now) {
                            for out in coalescer.flush() {
                                let _ = delta_tx.try_send(out);
                            }
                        }
                        coalescer.push(
                            thread_id.clone(),
                            correlation_id.clone(),
                            tool_call_id.clone(),
                            delta.stream,
                            delta.chunk,
                            delta.offset_bytes,
                            now,
                        );
                    }
                    Some(None) => {
                        for out in coalescer.flush() {
                            let _ = delta_tx.try_send(out);
                        }
                        break;
                    }
                    None => {
                        for out in coalescer.flush() {
                            let _ = delta_tx.try_send(out);
                        }
                    }
                }
            }
        });
        let outcome = ctx
            .exec_driver
            .execute(request, exec_delta_tx, ctx.cancel.clone())
            .await;
        let _ = forwarder.await;
        match outcome.map_err(|error| PrimitiveError::Exec(error.to_string()))? {
            ExecOutcome::Completed(receipt) => materialize(ctx, &receipt).await,
            ExecOutcome::Aborted(receipt) => materialize(ctx, &receipt).await,
            ExecOutcome::NeedsDecision(escalation) => {
                Err(PrimitiveError::DecisionRequired(Box::new(escalation)))
            }
        }
    }
}

async fn materialize(
    ctx: &PrimitiveContext,
    receipt: &ExecReceipt,
) -> Result<ExecResult, PrimitiveError> {
    let mut cas_ref = None;
    let mut truncated = false;
    match &receipt.spill {
        Some(OutputSpill::CasRef(existing)) => {
            cas_ref = Some(existing.clone());
            truncated = true;
        }
        Some(spill) => {
            let stream = ctx
                .exec_driver
                .open_spill_stream(spill)
                .await
                .map_err(|error| PrimitiveError::Exec(error.to_string()))?;
            let stored = ctx
                .cas
                .put_stream(stream, "text/plain")
                .await
                .map_err(|error| PrimitiveError::Cas(error.to_string()))?;
            cas_ref = Some(stored);
            truncated = true;
        }
        None => {}
    }
    Ok(ExecResult {
        exit_code: receipt.exit_code,
        output: receipt.inline_or_preview.clone(),
        cas_ref,
        truncated,
        duration_ms: receipt.duration_ms,
        timed_out: receipt.timed_out,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        TOOL_OUTPUT_CHUNK_MAX_BYTES, TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_OMISSION_MARKER,
        ToolOutputCoalescer,
    };
    use tokio::time::Instant;
    use xylitol_sdk::{CorrelationId, EphemeralDelta, OutputStream, ThreadId, ToolCallId};

    fn push_chunk(coalescer: &mut ToolOutputCoalescer, chunk: &str, offset: u64, now: Instant) {
        coalescer.push(
            ThreadId::from("th_test"),
            CorrelationId::from("corr_test"),
            ToolCallId::from("tc_test"),
            OutputStream::Stdout,
            chunk.to_owned(),
            offset,
            now,
        );
    }

    #[test]
    fn tool_output_coalescer_merges_chunks_within_window() {
        let mut coalescer =
            ToolOutputCoalescer::new(TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_CHUNK_MAX_BYTES);
        let now = Instant::now();
        push_chunk(&mut coalescer, "hello ", 0, now);
        push_chunk(&mut coalescer, "world", 6, now);
        assert!(coalescer.deadline().is_some());
        assert!(!coalescer.is_due(now));
        assert!(coalescer.is_due(now + TOOL_OUTPUT_COALESCE_WINDOW));
        let out = coalescer.flush();
        assert_eq!(out.len(), 1);
        match &out[0] {
            EphemeralDelta::ToolOutputChunk {
                chunk,
                offset_bytes,
                stream,
                ..
            } => {
                assert_eq!(chunk, "hello world");
                assert_eq!(*offset_bytes, 0);
                assert_eq!(*stream, OutputStream::Stdout);
            }
            other => panic!("unexpected delta: {other:?}"),
        }
        assert!(coalescer.deadline().is_none());
    }

    #[test]
    fn tool_output_coalescer_bounds_window_and_keeps_tail_with_omission_marker() {
        let mut coalescer =
            ToolOutputCoalescer::new(TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_CHUNK_MAX_BYTES);
        let now = Instant::now();
        let big = format!(
            "{}{}",
            "a".repeat(TOOL_OUTPUT_CHUNK_MAX_BYTES),
            "TAIL_MARKER"
        );
        push_chunk(&mut coalescer, &big, 0, now);
        let out = coalescer.flush();
        assert_eq!(out.len(), 1);
        match &out[0] {
            EphemeralDelta::ToolOutputChunk { chunk, .. } => {
                assert!(chunk.len() <= TOOL_OUTPUT_CHUNK_MAX_BYTES);
                assert!(chunk.starts_with(TOOL_OUTPUT_OMISSION_MARKER));
                assert!(chunk.ends_with("TAIL_MARKER"));
            }
            other => panic!("unexpected delta: {other:?}"),
        }
    }

    #[test]
    fn tool_output_coalescer_keeps_streams_separate() {
        let mut coalescer =
            ToolOutputCoalescer::new(TOOL_OUTPUT_COALESCE_WINDOW, TOOL_OUTPUT_CHUNK_MAX_BYTES);
        let now = Instant::now();
        push_chunk(&mut coalescer, "stdout", 0, now);
        coalescer.push(
            ThreadId::from("th_test"),
            CorrelationId::from("corr_test"),
            ToolCallId::from("tc_test"),
            OutputStream::Stderr,
            "stderr".into(),
            0,
            now,
        );
        let out = coalescer.flush();
        assert_eq!(out.len(), 2);
    }
}
