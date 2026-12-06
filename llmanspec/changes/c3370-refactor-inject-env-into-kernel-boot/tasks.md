## 1. 注入缝

- [ ] 1.1 新增 `EnvLookup` 类型与 `default_env()` 回落函数。
- [ ] 1.2 `BootOptions` / `BootstrapInput` 增加 `env` 字段，`bootstrap` / `resolve_assembly` 优先使用。

## 2. 其余 env 消费点

- [ ] 2.1 `boot.rs` agent 目录改用注入 env。
- [ ] 2.2 `plugin_bin_dir_with(get_env)`，`plugin_bin_dir` 保留为回落封装。
- [ ] 2.3 `LogSessionStore::default_dir_with(get_env)`；`BuildAgentOptions.env` 与 `build_baseline` 接线。

## 3. 测试改造

- [ ] 3.1 `boot.rs` 测试用 env map 取代 `set_var`。
- [ ] 3.2 `contract.rs` `IsolatedConfig` 改为 env map。
- [ ] 3.3 `subagent.rs` 测试同样改造。
- [ ] 3.4 删除不再需要的 `serial(env_global)` 标记。

## 4. 验证

- [ ] 4.1 内核测试二进制 `--test-threads=32` 连跑 40 轮零失败。
- [ ] 4.2 `just qa` 全绿。
- [ ] 4.3 CI 全绿。
