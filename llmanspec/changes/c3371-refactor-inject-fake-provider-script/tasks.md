## 1. 内核

- [x] 1.1 `FakeScript` + `FakeScriptHandle`（含 `from_env` 与各 setter）。
- [x] 1.2 `build_provider_with_script`；`build_provider` 退化为空脚本。
- [x] 1.3 `BootOptions` / `BootstrapInput` / `ResolvedAssembly` / `BuildAgentOptions` 增 `fake_script`。
- [x] 1.4 `boot()` 解析 `XYLITOL_FAKE_*` 一次得到 handle。
- [x] 1.5 删除 `thread_local!` 暂存区与全部旧 setter。

## 2. 测试改造

- [x] 2.1 BDD `AgentState` 持 `fake_script`；`scripted_model_builder` / `scripted_provider` 辅助。
- [x] 2.2 137 处旧 setter 调用改为 `agent.fake_script.*`。
- [x] 2.3 `assembly_fixture_tests` 改用 `BuildAgentOptions.fake_script`。
- [x] 2.4 删除 `serial(fake_provider)`。

## 3. 验证

- [x] 3.1 新增 `from_env_parses_every_knob` / `provider_build_consumes_script_once` / `separate_handles_do_not_share_state`。
- [x] 3.2 子进程链路实测：`XYLITOL_FAKE_TEXT=env-injected-text-42` → print 输出该文本。
- [x] 3.3 `just qa` 全绿：4105 测试、60/60 校验项。
- [x] 3.4 CI 全绿。
