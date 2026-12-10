---
depends_on: []
title: actor 回复时机对齐状态可见性
needs_specs_change: false
---

## Why

`run_actor` 在 `dispatch` 内部发送 oneshot 回复，回复之后才刷新快照、发布快照并把 runtime 放回 slot
（`crates/xylitol-runtime/src/driver/in_process/actor.rs:788-801`）。驱动调用方在回复后立即读取驱动状态时，
可能看到 `actor == None` 且 slot 为空：`model_registry()` 返回空注册表，`replace_model_registry()` 只排队
pending，`snapshot()` 回退到旧快照（`mod.rs:167-180`、`mod.rs:237-268`）。

2026-12-10 CRAP 运行 48448244643 attempt 1 因此失败：`boot::tests::reload_rebuilds_model_registry_from_config`
报 `2 model(s) built but 0 visible after replace (was 0)`（`crates/xylitol-kernel/src/boot.rs:899`）。
同一提交重跑通过。

已提交的 83852fbf 在 reload participant 循环内加 `driver.barrier().await` 作为边界守卫，只覆盖 reload 路径；
其他调用方（TUI 读 `available_models()`、`snapshot()` 回退）仍有同一窗口。本 change 把契约变成
“回复即状态可见”，从源头消除窗口。

## What Changes

- `run_actor`：`dispatch` 返回延迟回复闭包；post-dispatch（快照刷新、发布、`slot.put`）完成后再发送回复。
- `dispatch`：21 个 `reply(tx, ...)` 分支改为返回 `Some(defer(tx, value))`；`Barrier` 保持立即回复。
- 保留 `barrier()` 作为并发命令的防御：ctx 监听器或插件可能在回复后抢走 runtime。
- 回归测试：回复返回后 `model_registry()` 必须可见；现有 `barrier_returns_runtime_to_slot` 保持通过。
- 不改 live spec：`runtime-model-registry.feature` 的 `reload-rebuilds-registry` 规则与 `@flow` 不变。

## Verification

- `cargo nextest run -p xylitol-runtime -p xylitol-kernel --profile ci`
- `cargo llvm-cov nextest --workspace --all-features -E 'not package(xylitol-tui)' --profile ci --no-report`
- 临时放大窗口的对照实验：回复后延迟 20ms，确认无修复失败、有修复通过。
- `just qa`、`llman-sdd validate c3331-refactor-actor-reply-after-slot --check --strict`、
  `llman-sdd theorem check --deny-changes --run-verify`。
- `llman-sdd-review` 独立只读裁判。

## Further Notes

- 本 change 不改产品可观察行为，`needs_specs_change: false`。
- 架构不变量“回复即状态可见”落 `src/AGENTS.md`「会话 actor（硬约束）」节，随本 change 更新。
