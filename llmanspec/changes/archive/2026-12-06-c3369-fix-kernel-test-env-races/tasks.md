## 1. 补齐互斥标记（写者）

- [x] 1.1 `crates/xylitol-kernel/src/boot.rs`：`boot_ctx_registers_codemode_when_enabled`、`boot_with_self_check_print_profile` 加 `#[serial_test::serial(env_global)]`。
- [x] 1.2 `crates/xylitol-kernel/src/contract.rs`：7 个改写 env 的测试补齐；另 2 个原用默认键 `#[serial_test::serial]` 的测试改为 `env_global`。
- [x] 1.3 `crates/xylitol-kernel/src/subagent.rs`：`read_only_tools_keep_only_allowed_names` 补齐；`subagent_readonly_runs_fake_model` 改为 `serial(fake_provider, env_global)`。
- [x] 1.4 `plugins/xylitol-official-plugin-config/src/secret_env.rs`：`parse_skips_comments_and_blanks` 补齐。

## 2. 补齐互斥标记（读者）

- [x] 2.1 `bootstrap_tests.rs` 21 个、`composition.rs` 7 个、`config_sections.rs` 3 个：这些测试经 `build_agent` / `boot_with` 解析环境变量，与写者同属一把锁。

## 3. 验证

- [x] 3.1 内核测试二进制 `--test-threads=32` 连跑 40 轮零失败。修复前 12/40 轮失败；只补齐写者后仍 4/40 失败（`composition.rs`、`bootstrap_tests.rs`），补齐读者后归零。
- [x] 3.2 `just qa` 全绿：4105 测试、61/61 校验项（60 spec + 1 change）。
- [x] 3.3 无新增可移除注释；`prek` 全绿。
