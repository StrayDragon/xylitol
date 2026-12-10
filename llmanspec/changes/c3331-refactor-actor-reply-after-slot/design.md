# 设计：actor 回复时机对齐状态可见性

## 现状

```
driver 任务                       actor 任务
  |  send(command)                  |
  |------------------------------->|
  |                                | active.take() / from_slot()
  |                                | dispatch()
  |<---- reply(tx, value) ---------|   <-- 回复在这里
  |  (调用方恢复)                   |
  |                                | set_builtin_tools / set_session_id
  |                                | set_tools_frozen / refresh_snapshot
  |                                | snapshot.lock() = state.snapshot()
  |                                | slot.put(state.into_runtime())  <-- 状态可见在这里
```

回复与 `slot.put` 之间是跨线程窗口。调用方恢复后读 `model_registry()` 时，`actor == None` 且
`slot` 为空（runtime 在 actor 任务的 `active` 里），于是返回空注册表。

## 目标

回复只在 post-dispatch 完成、runtime 已放回 slot 之后发送。调用方恢复时，驱动状态已与命令一致。

## 实现

1. `dispatch` 签名改为 `async fn dispatch(state: &mut ActorState, command: DriverCommand) -> Option<Box<dyn FnOnce() + Send>>`。
2. 每个分支把 `reply(tx, value)` 换成 `return Some(defer(tx, value))`。
3. `defer` 辅助函数：

```rust
fn defer<T: Send + 'static>(
    tx: tokio::sync::oneshot::Sender<T>,
    value: T,
) -> Box<dyn FnOnce() + Send> {
    Box::new(move || {
        let _ = tx.send(value);
    })
}
```

4. `run_actor`：

```rust
let deferred = dispatch(&mut state, command).await;
// ... 现有 post-dispatch 与 slot.put ...
slot.put(state.into_runtime());
if let Some(reply) = deferred {
    reply();
}
```

5. `Barrier` 仍在 `run_actor` 循环顶部立即回复，不进入 `dispatch`。

## 审计

- 回复点 21 个，全部在 `dispatch` 内同步发送；没有异步任务稍后回复的分支。
- `dispatch` 内的 `await` 全部是 runtime 内部操作（`submit_turn`、`select_model`、`ensure_session`、
  `prepare_stage_name` 等），不等待调用方在收到回复后再动作；延迟回复不会引入死锁。
- 回复值类型：`EventStream`、`ModelInfo`、`Result<..., XyDriverError>`、`()`、`Vec<Arc<dyn XyTool>>`、
  `ToolsWriteOutcome`、`StageNamePrep` 等，均满足 `Send + 'static`。

## 风险

- 回复延迟增加 post-dispatch 的耗时（快照克隆、发布、slot.put），单次微秒级；所有命令同受影响。
- actor 在 dispatch 后 panic 时，调用方收到 oneshot 关闭错误而非成功；语义更正确，但属于行为变化。
- 并发命令（ctx 监听器、插件）仍可能在回复后立刻抢走 runtime；`barrier()` 保留作为防御。
- 改动面 21 个分支，机械但宽；用编译器与回归测试兜底。

## 验收判据

- 回复返回后 `driver.model_registry()` 必须返回命令安装的注册表。
- `barrier_returns_runtime_to_slot` 保持通过。
- 放大窗口对照实验：20ms 延迟下，无修复 exit=100、有修复 exit=0。
- `just qa` 通过；`llman-sdd validate --check --strict` 与 `theorem check --deny-changes --run-verify` 通过。
