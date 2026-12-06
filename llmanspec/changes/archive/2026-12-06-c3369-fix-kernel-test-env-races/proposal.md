---
depends_on: []
title: 内核测试进程级环境变量竞争修复
needs_specs_change: false
branch: sdd/c3369-fix-kernel-test-env-races
base_branch: main
base_sha: 2fe1b0893e3a63f7611f6737268299d25b602e51
---

## Why

内核测试通过 `unsafe { std::env::set_var / remove_var }` 改写进程级环境变量（`HOME`、`XYLITOL_CONFIG_DIR` 等），
但只有一部分测试挂了 `#[serial_test::serial(env_global)]`。同一测试二进制内并发执行时，
改 env 的测试会互相污染，也会污染那些依赖 env 解析配置的测试。

实测证据：直接运行 `xylitol_kernel` 测试二进制并设 `--test-threads=32`，40 轮里 `boot::tests::boot_ctx_registers_enabled_external_plugin_commands`、
`composition::tests::reload_empty_is_zero_cost_no_manager`、`subagent::tests::subagent_readonly_runs_fake_model` 等多处失败；
而同一套测试在 nextest 下（每测试一个进程）从不失败——问题被进程隔离掩盖了。

`cargo test`（本地常用）与任何进程内并发执行都会踩到，属于真实的可复现缺陷。

## What Changes

- 给全部改写进程级 env 的内核测试补齐 `#[serial_test::serial(env_global)]`：`boot.rs` 2 个、`contract.rs` 7 个、`subagent.rs` 1 个。
- 补齐 `plugins/xylitol-official-plugin-config/src/secret_env.rs` 中遗漏的 1 个（`parse_skips_comments_and_blanks`）。
- 补齐经 `build_agent` / `boot_with` 解析环境变量的**读者**测试（`bootstrap_tests.rs` 21 个、`composition.rs` 7 个、`config_sections.rs` 3 个），否则读者仍会读到写者留下的临时 `HOME`。
- 只加互斥，不改测试语义与断言。
- 验收：内核测试二进制 `--test-threads=32` 连跑 40 轮零失败（修复前会失败）。
