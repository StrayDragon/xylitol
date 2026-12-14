use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::time::timeout;

use xylitol_plugin_sdk::ToolTimeout;
use xylitol_plugin_sdk::XyToolCtx;
use xylitol_plugin_sdk::error::XyToolError;
use xylitol_plugin_sdk::host_env;
pub(crate) const BASH_TOOL_TIMEOUT_SECS: u64 = 120;

use super::accumulator::OutputAccumulator;
use xylitol_plugin_sdk::TypedTool;

const SIGTERM_GRACE_SECS: u64 = 5;

#[derive(Debug, Deserialize)]
pub struct BashArgs {
    command: String,
    #[serde(default)]
    #[allow(dead_code)]
    description: Option<String>,
    #[serde(default)]
    timeout: Option<i64>,
}

#[async_trait]
pub trait BashOperations: Send + Sync {
    async fn execute(
        &self,
        command: &str,
        tool_timeout: ToolTimeout,
        cancel: tokio_util::sync::CancellationToken,
        cwd: &Path,
    ) -> Result<BashOutput, BashError>;
}

#[derive(Debug, Clone)]
pub struct BashOutput {
    #[allow(dead_code)]
    pub stdout: String,
    #[allow(dead_code)]
    pub stderr: String,
    pub exit_code: i32,
    pub combined: String,
    pub truncated: bool,
    pub full_output_path: Option<String>,
}

#[derive(Debug, Clone)]
pub enum BashError {
    SpawnFailed(String),
    Timeout,
    Aborted,
}

#[derive(Default, Clone)]
#[allow(clippy::type_complexity)]
pub struct BashHooks {
    pub pre_spawn: Option<Arc<dyn Fn(&str) + Send + Sync>>,
    pub post_spawn: Option<Arc<dyn Fn(&BashOutput) + Send + Sync>>,
}

#[derive(Default, Clone)]
pub struct RealBashOperations {
    pub hooks: BashHooks,
}

#[async_trait]
impl BashOperations for RealBashOperations {
    async fn execute(
        &self,
        command: &str,
        tool_timeout: ToolTimeout,
        cancel: tokio_util::sync::CancellationToken,
        cwd: &Path,
    ) -> Result<BashOutput, BashError> {
        if let Some(ref hook) = self.hooks.pre_spawn {
            hook(command);
        }

        if cancel.is_cancelled() {
            return Err(BashError::Aborted);
        }

        let shell_cfg = crate::process::shell::find_bash(None);

        let mut spawn = Command::new(&shell_cfg.shell);
        spawn
            .args(&shell_cfg.args)
            .arg(command)
            .current_dir(cwd)
            .kill_on_drop(true)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        spawn.process_group(0);
        host_env::scrub_tokio_command(&mut spawn);
        let child = spawn
            .spawn()
            .map_err(|e| BashError::SpawnFailed(e.to_string()))?;

        let pid = child.id().unwrap_or(0);
        let mut output_fut = Box::pin(child.wait_with_output());

        let output = tokio::select! {
            _ = cancel.cancelled() => {
                terminate_and_reap(pid, &mut output_fut).await;
                return Err(BashError::Aborted);
            }
            r = graduated_timeout(&mut output_fut, tool_timeout.duration(), pid) => r,
        };

        let output = match output {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return Err(BashError::SpawnFailed(e.to_string())),
            Err(()) => return Err(BashError::Timeout),
        };

        let exit_code = output.status.code().unwrap_or(-1);
        let stdout_raw = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr_raw = String::from_utf8_lossy(&output.stderr).to_string();

        let mut acc = OutputAccumulator::new();
        if !stderr_raw.is_empty() {
            acc.append(stderr_raw.as_bytes());
        }
        if !stdout_raw.is_empty() {
            acc.append(stdout_raw.as_bytes());
        }
        let snapshot = acc.finish();
        let display = snapshot.display_content();

        let bash_output = BashOutput {
            stdout: display.clone(),
            stderr: String::new(),
            exit_code,
            combined: display,
            truncated: snapshot.truncated,
            full_output_path: snapshot
                .full_output_path
                .and_then(|p| p.to_str().map(|s| s.to_string())),
        };

        if let Some(ref hook) = self.hooks.post_spawn {
            hook(&bash_output);
        }

        Ok(bash_output)
    }
}

fn send_sigterm(pid: u32) {
    if pid == 0 {
        return;
    }

    #[cfg(unix)]
    {
        let pid = pid as i32;
        unsafe { libc::kill(-pid, libc::SIGTERM) };
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

async fn terminate_and_reap<F, T>(pid: u32, output_fut: &mut Pin<Box<F>>)
where
    F: Future<Output = Result<T, std::io::Error>>,
{
    if pid == 0 {
        return;
    }

    send_sigterm(pid);
    if tokio::time::timeout(Duration::from_secs(SIGTERM_GRACE_SECS), output_fut.as_mut())
        .await
        .is_ok()
    {
        return;
    }

    crate::process::group::kill_process_tree(pid);
    let _ = tokio::time::timeout(Duration::from_secs(2), output_fut.as_mut()).await;
}

async fn graduated_timeout<F, T>(
    fut: &mut Pin<Box<F>>,
    dur: Option<Duration>,
    pid: u32,
) -> Result<Result<T, std::io::Error>, ()>
where
    F: std::future::Future<Output = Result<T, std::io::Error>>,
{
    match dur {
        None => Ok(fut.as_mut().await),
        Some(d) => match timeout(d, fut.as_mut()).await {
            Ok(result) => Ok(result),
            Err(_elapsed) => {
                terminate_and_reap(pid, fut).await;
                Err(())
            }
        },
    }
}

pub struct BashTool {
    operations: Arc<dyn BashOperations>,
}

impl Default for BashTool {
    fn default() -> Self {
        Self {
            operations: Arc::new(RealBashOperations::default()),
        }
    }
}

impl BashTool {
    #[cfg(test)]
    pub fn with_operations(ops: impl BashOperations + 'static) -> Self {
        Self {
            operations: Arc::new(ops),
        }
    }

    #[cfg(test)]
    pub fn with_hooks(hooks: BashHooks) -> Self {
        Self {
            operations: Arc::new(RealBashOperations { hooks }),
        }
    }
}

#[async_trait]
impl TypedTool for BashTool {
    type Args = BashArgs;

    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "Execute a shell command on the local system. Supports timeout and abort. Use with caution."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Shell command to execute"
                },
                "description": {
                    "type": "string",
                    "description": "Human-readable description of what this command does"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Optional timeout in seconds; the model may request longer runs (e.g. a 10-minute build). Values are clamped to a 600s ceiling. Zero/negative invalid."
                }
            },
            "required": ["command"]
        })
    }

    fn execution_mode(&self) -> xylitol_plugin_sdk::XyToolExecutionMode {
        xylitol_plugin_sdk::XyToolExecutionMode::Sequential
    }

    async fn execute_typed(&self, ctx: &XyToolCtx, args: BashArgs) -> Result<String, XyToolError> {
        let BashArgs {
            command: cmd,
            description: _,
            timeout: requested,
        } = args;

        let tool_timeout = super::process::parse_tool_timeout(requested, BASH_TOOL_TIMEOUT_SECS)?;

        if ctx.cancel.is_cancelled() {
            return Err(XyToolError::Aborted);
        }

        if let Some(out_tx) = ctx.output_tx.clone() {
            return self
                .execute_streaming(
                    &cmd,
                    tool_timeout,
                    ctx.cancel.clone(),
                    out_tx,
                    &ctx.workspace,
                )
                .await;
        }

        let output = self
            .operations
            .execute(&cmd, tool_timeout, ctx.cancel.clone(), &ctx.workspace)
            .await
            .map_err(|e| match e {
                BashError::Aborted => XyToolError::Aborted,
                BashError::Timeout => XyToolError::Timeout(
                    tool_timeout
                        .duration()
                        .unwrap_or_else(|| Duration::from_secs(0)),
                ),
                BashError::SpawnFailed(msg) => {
                    XyToolError::ExecutionFailed(anyhow::anyhow!("spawn failed: {msg}"))
                }
            })?;

        Ok(serde_json::to_string(&bash_result_json(
            &output.combined,
            output.exit_code,
            output.truncated,
            &output.full_output_path,
        ))
        .expect("serde_json::to_string on Value/Map never fails"))
    }

    fn prompt_guidelines(&self) -> &[&str] {
        &[
            "Prefer specialized read/edit/write tools for file operations; use bash for shell commands.",
        ]
    }
}

impl BashTool {
    async fn execute_streaming(
        &self,
        cmd: &str,
        tool_timeout: ToolTimeout,
        cancel: tokio_util::sync::CancellationToken,
        out_tx: tokio::sync::mpsc::Sender<String>,
        cwd: &Path,
    ) -> Result<String, XyToolError> {
        use crate::bash_exec::InfraBashExecutor;
        use xylitol_plugin_sdk::{BashExecOpts, XyBashExecutor};

        let (chunk_tx, mut chunk_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        let forward = tokio::spawn(async move {
            while let Some(bytes) = chunk_rx.recv().await {
                let s = String::from_utf8_lossy(&bytes).into_owned();
                if out_tx.send(s).await.is_err() {
                    break;
                }
            }
        });

        let result = InfraBashExecutor::new()
            .execute(
                cmd,
                BashExecOpts {
                    cancel: Some(cancel),
                    chunk_tx: Some(chunk_tx),
                    timeout: tool_timeout,
                    cwd: Some(cwd.to_path_buf()),
                },
            )
            .await;

        let _ = forward.await;

        if matches!(result.outcome, xylitol_plugin_sdk::BashOutcome::Killed) {
            return Err(XyToolError::Aborted);
        }
        if matches!(result.outcome, xylitol_plugin_sdk::BashOutcome::TimedOut) {
            return Err(XyToolError::Timeout(
                tool_timeout
                    .duration()
                    .unwrap_or_else(|| Duration::from_secs(0)),
            ));
        }

        Ok(serde_json::to_string(&bash_result_json(
            &result.output,
            result.exit_code,
            result.truncated,
            &result.full_output_path,
        ))
        .expect("serde_json::to_string on Value/Map never fails"))
    }
}

fn bash_result_json<E: Into<serde_json::Value> + serde::Serialize>(
    combined: &str,
    exit_code: E,
    truncated: bool,
    full_output_path: &Option<String>,
) -> serde_json::Value {
    json!({
        "stdout": combined,
        "stderr": "",
        "exit_code": exit_code,
        "combined": combined,
        "truncated": truncated,
        "full_output_path": full_output_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_ctx;
    use std::path::PathBuf;
    use xylitol_plugin_sdk::XyTool;

    #[tokio::test]
    async fn test_bash_echo() {
        let tool = BashTool::default();
        let result = tool
            .execute(&test_ctx(), json!({"command": "echo hello"}))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["exit_code"], 0);
        assert!(v["stdout"].as_str().unwrap().contains("hello"));
    }

    #[tokio::test]
    async fn test_bash_exit_code_nonzero() {
        let tool = BashTool::default();
        let result = tool
            .execute(&test_ctx(), json!({"command": "exit 42"}))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["exit_code"], 42);
    }

    #[tokio::test]
    async fn test_bash_timeout() {
        let tool = BashTool::default();
        let result = tool
            .execute(&test_ctx(), json!({"command": "sleep 10", "timeout": 1}))
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_bash_missing_command() {
        let tool = BashTool::default();
        assert!(tool.execute(&test_ctx(), json!({})).await.is_err());
    }

    #[tokio::test]
    async fn test_bash_operations_trait_mock() {
        struct MockBash;

        #[async_trait]
        impl BashOperations for MockBash {
            async fn execute(
                &self,
                _command: &str,
                _tool_timeout: ToolTimeout,
                _cancel: tokio_util::sync::CancellationToken,
                _cwd: &Path,
            ) -> Result<BashOutput, BashError> {
                Ok(BashOutput {
                    stdout: "mock output".into(),
                    stderr: String::new(),
                    exit_code: 0,
                    combined: "mock output".into(),
                    truncated: false,
                    full_output_path: None,
                })
            }
        }

        let tool = BashTool::with_operations(MockBash);
        let result = tool
            .execute(&test_ctx(), json!({"command": "anything"}))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert!(v["stdout"].as_str().unwrap().contains("mock"));
    }

    #[tokio::test]
    async fn test_bash_hooks_get_called() {
        let pre_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let post_called = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let pre = pre_called.clone();
        let post = post_called.clone();

        let hooks = BashHooks {
            pre_spawn: Some(Arc::new(move |_cmd: &str| {
                pre.store(true, std::sync::atomic::Ordering::SeqCst);
            })),
            post_spawn: Some(Arc::new(move |_result: &BashOutput| {
                post.store(true, std::sync::atomic::Ordering::SeqCst);
            })),
        };

        let tool = BashTool::with_hooks(hooks);
        let _ = tool
            .execute(&test_ctx(), json!({"command": "echo hook-test"}))
            .await;

        assert!(pre_called.load(std::sync::atomic::Ordering::SeqCst));
        assert!(post_called.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    async fn test_bash_omit_timeout_uses_default_bound() {
        let tool = BashTool::default();
        let result = tool
            .execute(&test_ctx(), json!({"command": "sleep 2"}))
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["exit_code"], 0);
        let schema = TypedTool::parameters_schema(&tool);
        assert!(
            !schema.to_string().contains("unlimited"),
            "schema must not advertise unlimited: {schema}"
        );
    }

    #[tokio::test]
    async fn test_bash_zero_timeout_rejected() {
        let tool = BashTool::default();
        let err = tool
            .execute(&test_ctx(), json!({"command": "echo hi", "timeout": 0}))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("invalid timeout")
                || matches!(err, XyToolError::InvalidArgs(_)),
            "got {err}"
        );
    }

    #[tokio::test]
    async fn test_bash_streaming_respects_timeout() {
        let tool = BashTool::default();
        let (tx, _rx) = tokio::sync::mpsc::channel::<String>(8);
        let ctx = XyToolCtx::new("stream").with_output_tx(tx);
        let err = tool
            .execute(&ctx, json!({"command": "sleep 10", "timeout": 1}))
            .await
            .unwrap_err();
        assert!(matches!(err, XyToolError::Timeout(_)), "got {err}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_reaps_child_and_process_group() {
        fn read_pid(path: &Path) -> i32 {
            std::fs::read_to_string(path)
                .expect("pid file")
                .trim()
                .parse()
                .expect("pid")
        }

        async fn assert_process_gone(pid: i32) {
            for _ in 0..100 {
                let output = std::process::Command::new("ps")
                    .args(["-o", "stat=", "-p", &pid.to_string()])
                    .output()
                    .expect("ps");
                let stat = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if stat.is_empty() {
                    return;
                }
                assert!(
                    !stat.starts_with('Z'),
                    "pid {pid} must be reaped, not left as a zombie: {stat}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("pid {pid} survived cancellation");
        }

        let dir = tempfile::tempdir().expect("tmp");
        let shell_pid_file = dir.path().join("shell.pid");
        let child_pid_file = dir.path().join("child.pid");
        let cancel = tokio_util::sync::CancellationToken::new();
        let ctx = XyToolCtx::with_cancel("cancel-reap", cancel.clone()).with_workspace(dir.path());
        let command = format!(
            "echo $$ > '{}'; sleep 30 & echo $! > '{}'; wait",
            shell_pid_file.display(),
            child_pid_file.display()
        );
        let tool = BashTool::default();
        let handle =
            tokio::spawn(async move { tool.execute(&ctx, json!({"command": command})).await });
        for _ in 0..100 {
            if shell_pid_file.exists() && child_pid_file.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let shell_pid = read_pid(&shell_pid_file);
        let child_pid = read_pid(&child_pid_file);

        cancel.cancel();
        let result = handle.await.expect("join");
        assert!(
            matches!(result, Err(XyToolError::Aborted)),
            "got {result:?}"
        );
        assert_process_gone(shell_pid).await;
        assert_process_gone(child_pid).await;
    }

    async fn assert_pwd_runs_in_workspace(with_output: bool) {
        let dir = tempfile::tempdir().expect("tmp workspace");
        let tool = BashTool::default();
        let mut ctx = XyToolCtx::new("ws-pwd").with_workspace(dir.path());
        if with_output {
            let (tx, _rx) = tokio::sync::mpsc::channel::<String>(8);
            ctx = ctx.with_output_tx(tx);
        }
        let result = tool
            .execute(&ctx, json!({"command": "pwd"}))
            .await
            .expect("pwd must succeed");
        let v: Value = serde_json::from_str(&result).unwrap();
        let stdout = v["stdout"].as_str().unwrap_or("");
        let got = PathBuf::from(stdout.trim());
        assert_eq!(
            got.canonicalize().unwrap(),
            dir.path().canonicalize().unwrap(),
            "bash tool MUST run in the ctx workspace; got {stdout}"
        );
    }

    #[tokio::test]
    async fn test_bash_workspace_streaming_path() {
        assert_pwd_runs_in_workspace(true).await;
    }

    #[tokio::test]
    async fn test_bash_workspace_non_streaming_path() {
        assert_pwd_runs_in_workspace(false).await;
    }
}
