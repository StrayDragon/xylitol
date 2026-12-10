## 1. 回复时机

- [ ] 1.1 `crates/xylitol-runtime/src/driver/in_process/actor.rs`：新增 `defer` 辅助函数，`dispatch` 返回 `Option<Box<dyn FnOnce() + Send>>`。
- [ ] 1.2 21 个 `reply(tx, ...)` 分支改为 `Some(defer(tx, value))`；`Barrier` 保持立即回复。
- [ ] 1.3 `run_actor`：post-dispatch 与 `slot.put` 之后再执行延迟回复。
- [ ] 1.4 `src/AGENTS.md`「会话 actor（硬约束）」节补一条：命令回复必须晚于 runtime 回到 slot。

## 2. 回归测试

- [ ] 2.1 新增测试：命令回复返回后 `model_registry()` 必须可见命令安装的注册表。
- [ ] 2.2 `barrier_returns_runtime_to_slot` 保持通过。
- [ ] 2.3 放大窗口对照实验：20ms 延迟下无修复 exit=100、有修复 exit=0。

## 3. 验证

- [ ] 3.1 `cargo nextest run -p xylitol-runtime -p xylitol-kernel --profile ci`
- [ ] 3.2 `cargo llvm-cov nextest --workspace --all-features -E 'not package(xylitol-tui)' --profile ci --no-report`
- [ ] 3.3 `just qa`
- [ ] 3.4 `llman-sdd validate c3331-refactor-actor-reply-after-slot --check --strict`
- [ ] 3.5 `llman-sdd theorem check --deny-changes --run-verify`
- [ ] 3.6 `llman-sdd-review` 独立只读裁判
