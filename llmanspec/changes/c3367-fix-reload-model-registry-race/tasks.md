## 1. actor 屏障命令

- [ ] 1.1 `DriverCommand` 新增 `Settle { reply }`，`run_actor` 在取 runtime 之前拦截应答。
- [ ] 1.2 `dispatch` 保留穷举分支（直接应答，正常运行不触达）。

## 2. reload 接入

- [ ] 2.1 `reload_runtime` 在 `clear_tool_freeze` 之后 `settle`。
- [ ] 2.2 `settle` 在 `self.actor` 已持有时短路。

## 3. 验证

- [ ] 3.1 `cargo nextest run -p xylitol-kernel reload_rebuilds_model_registry_from_config` 重复 20 次全绿。
- [ ] 3.2 `llman-sdd validate --all --check` 全绿。
- [ ] 3.3 `just qa` 全绿。

## 4. 收口

- [ ] 4.1 提交实现并 `llman-sdd change archive`。
