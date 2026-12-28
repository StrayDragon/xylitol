//! 宿主压缩工具运行时：把压缩分叉里的只读工具调用绑定到内核的无账本临时执行缝面。

use async_trait::async_trait;
use std::sync::{Arc, OnceLock};
use tokio_util::sync::CancellationToken;
use xylitol_core::CoreEngine;
use xylitol_providers::{CompactionError, CompactionToolOutput, CompactionToolRuntime};
use xylitol_sdk::{ThreadId, ToolCallId};

/// 延迟绑定内核的临时工具运行时；启动期在 CoreEngine 创建后填充引擎句柄。
pub struct HostCompactionToolRuntime {
    engine: Arc<OnceLock<Arc<CoreEngine>>>,
}

impl HostCompactionToolRuntime {
    pub fn new(engine: Arc<OnceLock<Arc<CoreEngine>>>) -> Self {
        Self { engine }
    }

    /// 绑定已装配的 CoreEngine；仅首次绑定生效。
    pub fn bind(&self, engine: Arc<CoreEngine>) {
        let _ = self.engine.set(engine);
    }
}

#[async_trait]
impl CompactionToolRuntime for HostCompactionToolRuntime {
    async fn execute(
        &self,
        thread_id: &str,
        tool_call_id: &str,
        wire_name: &str,
        arguments_json: &str,
        cancel: CancellationToken,
    ) -> Result<CompactionToolOutput, CompactionError> {
        let Some(engine) = self.engine.get().cloned() else {
            return Err(CompactionError::Policy(
                "host compaction tool runtime is not bound to a CoreEngine".into(),
            ));
        };
        let thread_id = ThreadId::from(thread_id);
        let tool_call_id = ToolCallId::from(tool_call_id);
        let result = engine
            .execute_ephemeral_tool(&thread_id, &tool_call_id, wire_name, arguments_json, cancel)
            .await
            .map_err(|error| CompactionError::Provider(error.to_string()))?;
        Ok(CompactionToolOutput {
            is_error: result.is_error,
            content: result.content,
            exit_code: result.exit_code,
            executed: result.executed,
        })
    }
}
