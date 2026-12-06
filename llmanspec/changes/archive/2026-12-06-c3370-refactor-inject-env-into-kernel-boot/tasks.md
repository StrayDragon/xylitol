## 1. 注入缝

- [x] 1.1 `EnvLookup` 收敛到 `xylitol-plugin-sdk`（`Arc<dyn Fn(&str) -> Option<String> + Send + Sync>`），runtime 与 kernel 复导出。
- [x] 1.2 `BootOptions` / `BootstrapInput` 增加 `env` 与 `cwd`；`bootstrap` / `resolve_assembly` / `boot` 优先使用注入值，缺省回落 `process_get_env` 与 `current_dir()`。

## 2. 其余 env 消费点

- [x] 2.1 `boot.rs` agent 目录改用注入 env。
- [x] 2.2 `plugin_bin_dir_with(get_env)` 与 `approval_store_path_with(bin_dir)`；`boot_ctx` 计算一次后向下透传。
- [x] 2.3 `LogSessionStore::default_dir_with(get_env)`；`BuildAgentOptions.env` 与 `build_baseline` 接线。
- [x] 2.4 `ConfigPlugin` 增加 `env` / `cwd`，`apply` 走 `load_app_config_detailed_with`。
- [x] 2.5 驱动新增 `reload_env`，reload 的 `load_config` 改用注入 env 与 `reload_cwd()`。

## 3. 测试改造

- [x] 3.1 新增 `test_support::isolated_env(root)`：一次隔离 HOME / XYLITOL_CONFIG_DIR / XYLITOL_PLUGINS_DIR / XYLITOL_PROJECT_DIR。
- [x] 3.2 `boot.rs`、`contract.rs`、`subagent.rs` 改用注入 env，删除全部 `unsafe { set_var }` 与 `IsolatedConfig`。
- [x] 3.3 删除内核测试里全部 51 处 `serial_test::serial(env_global)`；保留 `fake_provider` 键。

## 4. 验证

- [x] 4.1 内核测试二进制 `--test-threads=32` 连跑 40 轮零失败。
- [x] 4.2 config 插件测试二进制 `--test-threads=32` 连跑 20 轮零失败。
- [x] 4.3 `just qa` 全绿：4105 测试、61/61 校验项、无新增可移除注释。
- [x] 4.4 CI 全绿。
