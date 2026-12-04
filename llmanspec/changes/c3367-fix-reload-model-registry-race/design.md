## 背景

`crates/xylitol-runtime/src/driver/in_process/actor.rs` 的 `run_actor` 每轮循环：
取 runtime（`active.take()` 或 `ActorState::from_slot(&slot)`）→ 应用 pending 覆盖 → `dispatch` → 尾段（写共享探针、`refresh_snapshot`、写共享快照、`slot.put` 归还）。
回复 sender 在各 `dispatch` 分支内部发出，因此回复早于尾段。

`reload_runtime`（`mod.rs`）当前序列：`clear_tool_freeze().await` → `fire_session_prepare(Reload)` → `hook.reload(...)`。
`clear_tool_freeze` 只等到 `dispatch` 内的回复，尾段可能尚未执行；此时 runtime 在 actor 的 `active` 里，
`replace_model_registry` 的 `ActorState::from_slot` 取不到，落到 `set_pending_model_registry`，`snapshot()` 回退到共享快照（旧值）。

## 决策

新增 `DriverCommand::Settle { reply }`，在 `run_actor` 的 `rx.recv()` 之后、取 runtime 之前拦截并直接应答。
因为 actor 只会在上一轮尾段执行完后才回到 `rx.recv()`，收到 `Settle` 即证明 `slot.put` 已完成。

`reload_runtime` 在 `clear_tool_freeze().await` 之后 `settle().await`：
- runtime 在 `slot` 中时，`Settle` 立即应答；随后参与者里的 `replace_model_registry` 经 `from_slot` 直接生效。
- actor 未 spawn（driver 侧持有 runtime，`self.actor` 为 `Some`）时 `settle` 直接返回，参与者本就作用在同一 runtime 上。
- actor 正忙时 `Settle` 排在其后，应答时该轮尾段已完成。

## 被否方案

- 把 `dispatch` 改成返回延迟回复、统一在 `slot.put` 之后应答：改动面覆盖全部命令分支，收益仅此一处，风险高。
- 让 `snapshot()` 优先读 `pending_model_registry`：只改读数不改时序，等于让 driver 报告尚未应用的注册表，掩盖真实状态。
- `reload_runtime` 里轮询 `slot` 是否已归还：非确定性等待，且引入超时语义。

## 风险与边界

- `Settle` 在 `dispatch` 的 match 中保留一个直接应答分支以保持穷举；正常运行不会走到（拦截发生在取 runtime 之前）。
- 参与者把 runtime 取回 driver 侧后，actor 任务会因取不到 runtime 而退出；下一条命令经 `ensure_actor_spawned` 重新拉起。
  该状态在现状的非竞态路径上同样存在（`replace_model_registry` 本来就会取回 runtime），本 change 不改变这一既有行为。
- 本 change 不改 BDD 步骤文本、不改规格、不改 wire 形状。

## 验证

- `cargo nextest run -p xylitol-kernel boot::tests::reload_rebuilds_model_registry_from_config` 重复多次不再偶发。
- `llman-sdd validate --all --check` 与 `just qa` 全绿。
