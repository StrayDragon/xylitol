- [x] 1.1 `obs_gate.rs` 重写：`ObsGate` 句柄 + `PROCESS_GATE`，删除 thread_local 作用域；更新单测
- [x] 1.2 `lib.rs` 导出调整；`generate.rs` / `token_estimator.rs` 增加 `obs_gate` 字段
- [x] 2.1 `AgentCapabilities` + `AgentBuilder` + `RuntimeBaseline` 增加 `obs_gate`
- [x] 2.2 `runtime/obs.rs` / `middleware.rs` 改读句柄；`react/mod.rs`、`support.rs`、`task_model.rs`、`compact_ops.rs`、`tool_exec.rs`、`dispatch.rs` 传句柄
- [x] 2.3 压缩 span 走 `CompactionSummaryBinding.generate_options.obs_gate`，`XyCompaction` 三方法签名不动
- [x] 3.1 provider-openai / provider-anthropic `trace.rs` 收句柄；4 处 native 调用点传 `options.obs_gate`；单测改用显式句柄
- [x] 3.2 compaction 插件 `AgentCompactionSpan::start` / `export_skipped` 收句柄
- [x] 4.1 kernel `composition` / `assembly` / `bootstrap` / `boot` 增加 `obs_gate`；`init_logging` 返回值化
- [x] 5.1 BDD 夹具 `AgentState.obs_gate`；helpers 经 `set_obs_gate` 注入
- [x] 5.2 观测场景改写夹具句柄；删除 `OBS_GATE_LOCK` 与 `arm_anthropic_obs_gates`
- [x] 6.1 定向单测 + 定向 BDD 绿
- [x] 6.2 裸跑 BDD 二进制 `--test-threads=32` 16 轮零失败
- [x] 6.3 `just qa` 绿
- [x] 7.1 裁判 CRITICAL：obs 插件 `apply` 丢弃闸门状态 → 新增 `init_logging_into`，插件与 CLI 共用
- [x] 7.2 裁判 CRITICAL：`c2826` 闸门断言恒真 → 挂载 collector 并断言零 span
- [x] 7.3 裁判 WARNING：压缩后结算 `compute_after_compaction_settlement` 补 gate
- [x] 7.4 裁判 WARNING：`AgentIterationSpan::start` 收 gate 参数，去掉进程闸门回退
- [x] 7.5 裁判 WARNING：BDD 剩余 5 处进程闸门写入改局部句柄
- [x] 7.6 裁判 WARNING：proposal 陈旧表述与轮次数字对齐事实

## 验收证据

- 单测：`cargo nextest run` 七个受影响 crate，1119/1119 绿。
- 定向 BDD：观测 / loop / 压缩 / 任务模型 / tui-host 125/125 绿。
- 压测：裸跑 `bdd` 二进制 `--test-threads=32`，16 轮共 16 次全绿（1230/1230）。
- 基线对照（`git stash` 掉本改动后同一二进制、`--test-threads=64`，6 轮）：
  `test_io_gate_off` 6/6 失败，`test_c2826_otel_default_none` 2/6 失败。
- 改动后 `--test-threads=64` 10 轮：上述两项 0 次失败。
- 残留 flake：`test_ath_c3400_render_overflow_degradation`（TUI 渲染降级）在基线与改动后同频出现，
  单模块隔离跑 40/40 绿，属既有跨模块全局状态问题，不在本 change 范围。
- `just qa`：4109/4109 测试绿，61/61 条目绿，可移除注释 0。
