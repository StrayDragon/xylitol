## 1. actor 屏障命令

- [x] 1.1 `DriverCommand` 新增 `Barrier { reply }`，`run_actor` 在取 runtime 之前拦截应答。
- [x] 1.2 `dispatch` 保留穷举分支（直接应答，正常运行不触达）。

## 2. reload 接入

- [x] 2.1 `reload_runtime` 在 `clear_tool_freeze` 之后 `barrier`。
- [x] 2.2 `barrier` 在 `self.actor` 已持有时短路。

## 3. 验证

- [x] 3.1 `barrier_returns_runtime_to_slot` 钉住屏障契约；内核 `reload_rebuilds_model_registry_from_config` 连跑 20 次 + 并发 8×5 全绿。
- [x] 3.2 `llman-sdd validate --all --check` 61/61 全绿。
- [x] 3.3 `just qa` 全绿（4105 tests / 61 validate items）。

## 4. 收口

- [x] 4.1 提交实现并 `llman-sdd change archive`。
