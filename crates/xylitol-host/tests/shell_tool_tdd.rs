//! `ShellTool` 组件测试：进程组协作取消、>64 KiB 输出经 `ExecDriver` 溢写入 `CasStore`。

use serde_json::json;
use std::fs;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xylitol_core::DirectLocalExecutor;
use xylitol_host::{HostConfig, HostRuntime, ShellTool};
use xylitol_sdk::*;

fn shell_ctx(
    cas: Arc<dyn CasStore>,
    driver: Arc<dyn ExecDriver>,
    delta_tx: mpsc::Sender<EphemeralDelta>,
    cancel: CancellationToken,
    project_root: &std::path::Path,
) -> ToolExecContext {
    ToolExecContext {
        thread_id: ThreadId::from("th_shell_test"),
        correlation_id: CorrelationId::from("corr_shell_test"),
        tool_call_id: ToolCallId::from("tc_shell_test"),
        exec_idempotency_key: IdempotencyKey::from("tc_shell_test:attempt:1"),
        effective_project_root: project_root.to_path_buf(),
        exec_driver: driver,
        cas,
        delta_tx,
        cancel,
    }
}

#[tokio::test]
async fn shell_tool_cancels_process_group_and_spills_large_output_to_cas() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("proj");
    fs::create_dir_all(&project).unwrap();

    let runtime = Arc::new(
        HostRuntime::boot(HostConfig::new(dir.path().join("data")))
            .await
            .unwrap(),
    );
    let cas: Arc<dyn CasStore> = runtime.storage().clone();
    let driver: Arc<dyn ExecDriver> = Arc::new(DirectLocalExecutor::new(Arc::clone(&cas)));
    let tool = ShellTool::new();
    assert_eq!(tool.descriptor().wire_name, "bash");
    assert_eq!(tool.descriptor().plugin_id, "xylitol.builtin.shell");

    // ~keep 等真实 stdout 首字节到达再取消，确保覆盖进程组回收路径而非启动前短路。
    let cancel = CancellationToken::new();
    let (delta_tx, mut delta_rx) = mpsc::channel(64);
    let watcher_cancel = cancel.clone();
    let watcher = tokio::spawn(async move {
        if delta_rx.recv().await.is_some() {
            watcher_cancel.cancel();
        }
    });
    let ctx = shell_ctx(
        Arc::clone(&cas),
        Arc::clone(&driver),
        delta_tx,
        cancel.clone(),
        &project,
    );
    let outcome = tool
        .execute(
            ctx,
            json!({ "command": "printf 'begin'; exec sleep 60", "timeout_ms": 60_000 }),
        )
        .await
        .unwrap();
    watcher.await.unwrap();
    match outcome {
        ToolExecOutput::Aborted {
            reason,
            partial_output,
        } => {
            assert_eq!(reason, AbortReason::Cancelled);
            assert!(partial_output.is_some(), "取消时应保留已产出的部分输出");
        }
        other => panic!("取消后必须返回 Aborted，实际: {other:?}"),
    }

    // ~keep 98304 字节刻意越过 64 KiB 阈值，验证驱动器与工具层无截断落盘 CAS。
    let (delta_tx, _delta_rx) = mpsc::channel(64);
    let ctx = shell_ctx(
        Arc::clone(&cas),
        Arc::clone(&driver),
        delta_tx,
        CancellationToken::new(),
        &project,
    );
    let outcome = tool
        .execute(
            ctx,
            json!({ "command": "printf 'a%.0s' {1..98304}", "timeout_ms": 60_000 }),
        )
        .await
        .unwrap();
    match outcome {
        ToolExecOutput::Completed {
            is_error, output, ..
        } => {
            assert!(!is_error, "正常退出不应标记为错误");
            let PayloadOrCas::Cas(cas_ref) = output else {
                panic!("96 KiB 输出必须溢写为 CAS 引用，实际: {output:?}");
            };
            assert_eq!(cas_ref.byte_len, 98_304);
            let bytes = cas
                .get_bytes(&cas_ref.blake3)
                .await
                .unwrap()
                .expect("CAS 中必须存在溢写对象");
            assert_eq!(bytes.len(), 98_304);
            assert!(bytes.iter().all(|b| *b == b'a'));
        }
        other => panic!("大输出应正常完成，实际: {other:?}"),
    }

    runtime.shutdown().await.unwrap();
}
