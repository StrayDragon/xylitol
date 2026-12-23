//! `quickjs-oxide` 沙箱：不暴露任何原生 OS 能力的进程内 JS 执行与异步桥接。

pub mod convert;
pub mod runner;

pub use runner::{BridgeError, BridgeNamespace, NoBridge, SandboxBridge, run_script};

use quickjs_oxide::engine::api::core::{Host, Stream};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// 沙箱墙钟超时原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxAbort {
    Timeout,
    Cancelled,
}

/// 沙箱结构化错误；`code` 稳定供上层与模型消费。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl SandboxError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            name: None,
            stack: None,
            details: None,
        }
    }
}

impl std::fmt::Display for SandboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SandboxError {}

/// 单次沙箱执行结果；即使 JS 抛错或中断也返回结构化结果而非宿主崩溃。
#[derive(Debug, Clone)]
pub struct JsRunOutcome {
    pub result: Result<serde_json::Value, SandboxError>,
    pub abort: Option<SandboxAbort>,
    pub duration_ms: u64,
    pub output: String,
    pub output_truncated: bool,
}

impl JsRunOutcome {
    pub fn error(error: SandboxError) -> Self {
        Self {
            result: Err(error),
            abort: None,
            duration_ms: 0,
            output: String::new(),
            output_truncated: false,
        }
    }
}

/// 沙箱资源围栏与传输上限。
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub timeout: Duration,
    pub heap_bytes: usize,
    pub stack_limit: u32,
    pub native_depth_limit: u32,
    pub stack_bytes: usize,
    pub max_json_depth: usize,
    pub max_json_bytes: usize,
    pub max_output_bytes: usize,
    pub filename: String,
    pub expose_console: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(30_000),
            heap_bytes: 32 << 20,
            stack_limit: 512 * 1024,
            native_depth_limit: 64,
            stack_bytes: 4 << 20,
            max_json_depth: 64,
            max_json_bytes: 4 << 20,
            max_output_bytes: 32 * 1024,
            filename: "run_code.js".into(),
            expose_console: false,
        }
    }
}

pub(crate) const ABORT_NONE: u8 = 0;
pub(crate) const ABORT_TIMEOUT: u8 = 1;
pub(crate) const ABORT_CANCELLED: u8 = 2;

pub(crate) fn abort_from_signal(signal: &AtomicU8) -> Option<SandboxAbort> {
    match signal.load(Ordering::Acquire) {
        ABORT_TIMEOUT => Some(SandboxAbort::Timeout),
        ABORT_CANCELLED => Some(SandboxAbort::Cancelled),
        _ => None,
    }
}

pub(crate) fn interrupt_error(abort: SandboxAbort) -> SandboxError {
    SandboxError::new(
        "INTERRUPTED",
        match abort {
            SandboxAbort::Timeout => "script execution timed out",
            SandboxAbort::Cancelled => "script execution cancelled",
        },
    )
}

/// 有界主机输出缓冲：沙箱内打印永不无限占用宿主内存。
#[derive(Clone)]
pub(crate) struct BoundedOutput {
    buffer: Rc<RefCell<Vec<u8>>>,
    truncated: Rc<Cell<bool>>,
    limit: usize,
}

impl BoundedOutput {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            buffer: Rc::new(RefCell::new(Vec::new())),
            truncated: Rc::new(Cell::new(false)),
            limit,
        }
    }

    pub(crate) fn append(&self, text: &[u8]) {
        let mut buffer = self.buffer.borrow_mut();
        let remaining = self.limit.saturating_sub(buffer.len());
        if text.len() > remaining {
            buffer.extend_from_slice(&text[..remaining]);
            self.truncated.set(true);
        } else {
            buffer.extend_from_slice(text);
        }
    }

    pub(crate) fn snapshot(&self) -> (String, bool) {
        let buffer = self.buffer.borrow();
        (
            String::from_utf8_lossy(&buffer).into_owned(),
            self.truncated.get(),
        )
    }
}

/// 显式沙箱宿主：文件不可读、睡眠空操作、输出有界、超时由截止时间熔断。
pub struct SandboxHost {
    deadline: Instant,
    abort_signal: Arc<AtomicU8>,
    output: BoundedOutput,
}

impl SandboxHost {
    pub(crate) fn new(
        deadline: Instant,
        abort_signal: Arc<AtomicU8>,
        output: BoundedOutput,
    ) -> Self {
        Self {
            deadline,
            abort_signal,
            output,
        }
    }
}

impl Host for SandboxHost {
    fn write(&mut self, _stream: Stream, text: &[u8]) {
        self.output.append(text);
    }

    fn read_file(&mut self, _path: &str) -> Option<String> {
        None
    }

    fn sleep_ms(&mut self, _milliseconds: f64) {}

    fn interrupt(&mut self) -> bool {
        if Instant::now() >= self.deadline {
            let _ = self.abort_signal.compare_exchange(
                ABORT_NONE,
                ABORT_TIMEOUT,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            true
        } else {
            false
        }
    }
}
