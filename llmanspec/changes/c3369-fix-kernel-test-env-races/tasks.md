## 1. 补齐互斥标记

- [ ] 1.1 `crates/xylitol-kernel/src/boot.rs`：`boot_ctx_registers_codemode_when_enabled`、`boot_with_self_check_print_profile` 加 `#[serial_test::serial(env_global)]`。
- [ ] 1.2 `crates/xylitol-kernel/src/contract.rs`：7 个改写 env 的测试补齐同一标记。
- [ ] 1.3 `crates/xylitol-kernel/src/subagent.rs`：`read_only_tools_keep_only_allowed_names` 补齐。
- [ ] 1.4 `plugins/xylitol-official-plugin-config/src/secret_env.rs`：`parse_skips_comments_and_blanks` 补齐。

## 2. 验证

- [ ] 2.1 内核测试二进制 `--test-threads=32` 连跑 40 轮，零失败。
- [ ] 2.2 `just qa` 全绿。