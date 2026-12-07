---
depends_on: []
title: 观测闸显式注入
needs_specs_change: false
branch: sdd/c3372-refactor-inject-obs-gate
base_branch: main
base_sha: bd63040e07d3a845d5630e4be1be4b7579660bb2
---

## Why

观测闸（provider trace 闸门 + observation IO 档位）由 `xylitol-plugin-sdk` 的进程级静态量承载：
`PROVIDER_TRACE_ACTIVE` / `OBSERVATION_IO_TIER` / `TOOL_OBSERVATION_IO_TIER`。生产侧只在启动时由
obs 插件 `init_logging` 写一次，语义是「本进程是否导出观测」。

问题出在测试侧：BDD 场景为了覆盖「开 / 关」两态，直接改写这三个进程级静态量。
`tests/bdd/steps_app_tui_host.rs` 的 `w_init_instant_file_logging` 还做无锁读-改-写（读出快照、跑 init_logging、再写回），
与 `steps_loop_middleware.rs` 的裸写、`bindings_otel_obs.rs` 的串行写交错时会发生丢失更新：
某个场景把闸门写回过期快照 `true`，闸门就卡在 ON，随后断言「闸门为关」的场景必失败。

裸跑 BDD 二进制 `--test-threads=32` 时 `test_io_gate_off` 8/8 轮失败；基线 `590beba4` 同样 8/8 失败，
`--test-threads=64` 下 `bd63040e` 6/6 失败，证明这是既有竞态、与本轮任何改动无关。
nextest 每测试一进程，进程级静态量天然不跨进程，所以 CI 从未暴露它。

`sdk` 里原本还有 `SCOPED_GATES`（`thread_local`）与 `ObsGateScope` 作为作用域覆盖，但 `thread_local`
在 tokio 多线程 runtime 下随任务迁移失效（与 c3371 fake 脚本同一失效模式），不能作为可靠 seam。

根因：观测闸是装配期就该确定的显式输入，却被当成隐式全局状态，测试只能靠改写全局来配置它。

## What Changes

- 新增 `ObsGate` 句柄（`Arc` 承载三个原子量）与 `ObsGateState` 快照；进程级静态量收敛为一个 `PROCESS_GATE` 实例，
  自由函数改为委托它，插件 SDK 既有环境态 API 不变。
- 删除 `SCOPED_GATES` / `ObsGateScope` / `with_gates_mut`；依赖它的单测改为构造显式 `ObsGate::new()`。
- 注入点：`AgentCapabilities.obs_gate`（runtime span 与 loop 中间件）、`XyGenerateOptions.obs_gate`（provider 适配器 trace）、
  `EstimateOpts.obs_gate`（token 估算 span）、压缩 span 取 `CompactionSummaryBinding.generate_options.obs_gate`；
  `XyCompaction` 三方法签名不变。
- 装配链新增 `obs_gate`：`BootOptions` → `BootstrapInput` → `ResolvedAssembly` → `BuildAgentOptions` → `AgentBuilder`。
- `init_logging` 改为返回 `Option<ObsGateState>`，不再直接写进程级静态量；`init_logging_into` 把状态落到调用方给的句柄，
  obs 插件与 CLI 都经它落到 `PROCESS_GATE`，BDD 落到夹具句柄。
- BDD 夹具 `AgentState` 持 `obs_gate`，各观测场景改写夹具句柄而非全局；删除 `OBS_GATE_LOCK`，
  `#[serial]` 保留（`obs_session` 仍是进程级上下文）。

## Impact

- 生产行为不变：无 `[otel]` 配置时闸门仍为关，配置后仍按原档位导出。
- 测试不再依赖进程级可变全局，裸跑 BDD 高并发不再出现闸门丢失更新。
- 插件 SDK 移除一个不可靠的 thread-local seam，净减少全局可变状态。
