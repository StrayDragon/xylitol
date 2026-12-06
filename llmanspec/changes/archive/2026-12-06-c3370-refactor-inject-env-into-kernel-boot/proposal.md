---
depends_on: []
title: 内核启动环境变量显式注入
needs_specs_change: false
branch: sdd/c3370-refactor-inject-env-into-kernel-boot
base_branch: main
base_sha: a77e7fd35c330873c76df4e06eec8fc13c53a67a
---

## Why

内核启动链路通过进程级环境变量解析配置与目录：`process_get_env` 直接读 `std::env`，
`boot.rs` 用 `dirs::home_dir()` 算 agent 目录，`external_plugin::plugin_bin_dir()` 读 `XYLITOL_PLUGINS_DIR` / `HOME`，
`composition::build_baseline` 用 `LogSessionStore::default_dir()` 算会话目录。

测试要指定这些输入时只能 `unsafe { set_var }` 改进程环境。于是同一测试二进制内并发执行时，
写 env 的测试会污染读 env 的测试——`c3369` 只能靠给 44 个测试加 `serial(env_global)` 互斥来绕开，
既不防回归（新测试不会再被拦住），也牺牲了并发信号。

根因是环境变量被当成隐式全局状态，而不是启动输入。

## What Changes

- 新增 `EnvLookup`（`Arc<dyn Fn(&str) -> Option<String> + Send + Sync>`），默认实现仍是 `process_get_env`。
- `BootOptions` / `BootstrapInput` 增加 `env` 字段；`bootstrap`、`resolve_assembly`、`boot` 优先用注入值。
- `plugin_bin_dir` 与 `LogSessionStore::default_dir` 增加 `_with(get_env)` 变体，生产默认行为不变。
- `BuildAgentOptions` 增加 `env` 字段，`build_baseline` 用它算会话目录。
- 内核测试改用显式 env map，不再 `set_var`；删除因此不再需要的 `serial(env_global)` 标记。
- 验收：内核测试二进制 `--test-threads=32` 连跑 40 轮零失败，且 `just qa` / CI 全绿。
