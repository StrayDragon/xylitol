---
depends_on: []
title: fake provider 脚本显式注入
needs_specs_change: false
branch: sdd/c3371-refactor-inject-fake-provider-script
base_branch: main
base_sha: 0ca6d5e833da295d9ffc9aea3d2f052e1c924ba6
---

## Why

fake provider 的运行期旋钮走两条隐式通道：进程内用 `thread_local!` 暂存（`set_fake_text` 等），
跨进程用 `XYLITOL_FAKE_*` 环境变量。`build_provider` 在建模型时先取 thread-local，再回落读 env。

两个通道都在 provider 构造点被读取，而构造点埋在 `AgentCapabilities` 的 `model_builder` 闭包里：
测试只能靠「先摆好全局状态，再等工厂来取」这种时序耦合来配置输出。
于是 `thread_local` 在 tokio 多线程 runtime 下会随任务迁移而丢失（同一场景不同 step 可能落在不同 worker），
`serial(fake_provider)` 只是把这层时序耦合掩盖成互斥。

根因是 fake 脚本被当成隐式全局状态，而不是 agent 装配的显式输入。

## What Changes

- 新增 `FakeScript`（纯数据）与 `FakeScriptHandle`（`Arc<Mutex<_>>`），带 `set_text` / `set_tool_call` 等方法。
- `build_provider_with_script(config, hooks, &handle)` 在构造点从 handle 取脚本；`build_provider` 退化为空脚本默认值。
- `BootOptions` / `BootstrapInput` / `ResolvedAssembly` / `BuildAgentOptions` 增加 `fake_script`。
- `boot()` 在进程边界把 `XYLITOL_FAKE_*` 解析成 handle（仅一次），子进程 e2e 行为不变。
- 删除 `thread_local!` 暂存区、`reset_fake_state` / `set_fake_*` 与 `serial(fake_provider)` 键。
- BDD 侧 `AgentState` 持 `fake_script`，`scripted_model_builder` / `scripted_provider` 两个辅助函数统一绑定。

## Impact

- 生产行为不变：无 `XYLITOL_FAKE_*` 时 fake provider 仍返回默认文本。
- 测试不再依赖执行线程，也不再需要互斥标记。
