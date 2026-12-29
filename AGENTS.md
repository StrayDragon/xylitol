<!-- LLMANSPEC:START -->

本项目以 `llmanspec/` 承载 llman-sdd 工作流；动手前先读 `llmanspec/AGENTS.md`（托管块，每会话仅加载一次）。
已启用的可选模块配置：specs、glossary、theorems（见 `llmanspec/config.yaml` 的 `modules:` 段）。
<!-- LLMANSPEC:END -->

# 仓库级 Agent 指南

XYlitol（命令 / crate：`xylitol`）是一个面向个人开发者的开箱即用 coding agent。Rust workspace，7 crate + `app/`。

## 产品哲学

**Agent Harness = 给 LLM 的操作系统。** 模型像 CPU，`[[ContextEpoch]]` 像易失内存页，Harness 像内核：在 `[[Session]]` 与 `[[Thread]]` 之上负责 `[[Fact]]` 账本（`facts` 表）、`[[EpochRollup]]` 累积沉淀、`[[EpochManifest]]` 不可变清单、资源仪表、崩溃恢复与 `ExecDriver` 执行边界。单目录为 Project，多目录集合为 Workspace（与 VS Code / AGY 一致）。

**能力告知，而非剧本束缚。** Harness 告知模型有什么能力、怎么用、有哪些环境与验证手段、资源仪表（Meter），但不限制模型如何组合。面对前沿强模型，预设的多步剧本只会拖累能力发挥；`todo` / `workflow` / `self-heal` 一律是可选中间件/插件，绝不写死进 core。

**V1 裸奔优先。** 不内置 trust 与 OS 沙箱，默认 allow-all。但 core 保留两个零开销 T0 缝面（`ExecDriver`、`[[DecisionGate]]`），V1 用直通实现，未来外部沙箱作为独立侧面产品零侵入接入。

**移除即改写，不留墓碑。** 无对外稳定承诺：大胆破坏性清理，文档与代码中不写「曾 / 原名 / 已退役」。

## 三级变化面（T0 / T1 / T2）

判别铁律：替换该条款，客户端或外部协议适配器（`*Adapter`）**是否被迫同步修改**？

| 级别 | 含义 | 归属 |
|---|---|---|
| **T0 不变面** | 跨客户端、跨协议、跨插件共同依赖的语义契约 | `xylitol-sdk` + `xylitol-core`，写进 `llmanspec/specs/` |
| **T1 可演进策略面** | 现行默认策略，可经配置单或中间件替换 | YAML 配置单 / 内置插件模块 |
| **T2 变量面** | 高频变动的 UI、协议、存储、Provider 方言 | `app/`、`xylitol-storage`、`xylitol-providers`、`xylitol-mcp`、`xylitol-host` 适配层 |

T0 真言是行为契约的唯一真源，先读 `llmanspec/specs/`；本文件不复述其条款。

UI / 展示层属于 T2 变量面，由硬定理 `layer-and-dependency-boundaries`（[layer-and-dependency-boundaries.yaml](llmanspec/theorems/layer-and-dependency-boundaries.yaml)）强制约束不写入 `llmanspec/specs/` 与内核；前端四槽位分工（稳定原则归 [app/DESIGN.md](app/DESIGN.md)、色值/符号/界面状态机代码化收口于 `app/`、视觉比选与实机验收归 `.anyfacts/`）见 [app/AGENTS.md](app/AGENTS.md)。

## 架构不变量

- **10 分钟可删原则**：任何新引入的 T1/T2 策略模块、配置语法或适配层，必须能在新模型原生内化其能力后 10 分钟内整块删除且不伤 `xylitol-sdk` / `xylitol-core` / `xylitol-storage`，否则属于过度耦合。
- **同 `[[ContextEpoch]]` 前缀严格不可变与只遮蔽不删除**：纪元首个 LLM 请求发出后，`system_blocks`、`tools` 与已发出消息前缀只追加，运行期增量（`context.delta`、Hook 结果、`[meter]`、`$skill` 按需披露）只能尾部追加；临时禁权走 `[[DecisionGate]]` Fail-Closed 遮蔽，绝不增删 `tools[]`；仅 Epoch 轮换时重建前缀并按 `supersedes_key` Treeshake。
- **Schema-Hash 双轨切模型与禁纯文本伪工具折叠**：同 `tool_manifest_hash` 走 In-Place 新纪元 + 读时纯函数 Protocol Normalizer，异构工具契约走 Explicit Epoch Handoff 或 Fork；历史 `ToolCall` 绝不折叠为纯文本伪工具块（防 Few-Shot 伪调用自锁与格式漂移）。
- **Rust 原语 vs JS 变量层**：Rust 只沉淀不可绕过宿主原语（`ExecDriver`、`fs.*`、`cas.*`、插件/宿主元工具）与生命周期/边界闸门；常规面向 LLM 的工具外衣、描述变体与通用 `run_code` 由进程内 JS 沙箱承接，易变策略外置配置单或插件。
- **双总线分离**：`[[Fact]]` 账本（`xylitol-core` + `xylitol-storage`，零 `rutis` 依赖）是唯一持久化与投影真源；`rutis` 事件总线仅在 `xylitol-host` 作为运行时插件协作枢纽，`quickjs-oxide` 工具沙箱直连 `HostPrimitives` 而不绕桥。

## 7 Crate 版图

```text
crates/
├── xylitol-sdk         T0 契约层：词表、接口、纯数据（零 workspace / rutis / HTTP / SQLite / UI / 厂商 SDK）
├── xylitol-core        事件驱动微内核：[[Fact]] 账本、[[Thread]] 单写者状态机、turn 执行、取消、预算熔断（仅可依赖 xylitol-sdk）
├── xylitol-storage     SQLite WAL 账本（facts/threads/context_epochs/pending_decisions）+ BLAKE3/Zstd CAS + Git 影子索引快照
├── xylitol-providers   OpenAI Responses / Anthropic Messages 基类 SDK + models.dev 目录 + YAML 配置单
├── xylitol-mcp         MCP client + MCP Apps 宿主桥 + 非阻塞 Gateway
├── xylitol-host        组合根与守护进程（唯一允许依赖 rutis 的 crate）
└── xylitol-cli         唯一用户主入口（内嵌 nsh TUI / web / serve / print / acp / mcp）
app/                    nsh TSX 应用（TUI + Web 同源）
```

**3 条机械强制依赖铁律**（`scripts/check_crate_graph.py`）：

1. 契约与内核叶子约束：`xylitol-sdk` 零 workspace 依赖，`xylitol-core` 仅允许依赖 `xylitol-sdk`；两者均不得依赖 `rutis`、`rusqlite`、`reqwest`、`rmcp`、`nsh-*` 或厂商 SDK。
2. `rutis` / `rutis-loader` 只允许出现在 `xylitol-host`；插件之间禁止直接互调，只经 SDK 接口与事件通信。
3. `nsh-*` 只允许出现在 `app/` 与 `xylitol-cli` 的界面挂载层。

## 注释与术语纪律

- **中文注释优先**：代码、脚本与配置中的说明注释优先使用**中文**；注释只解释「为什么」、边界约束或不可见的外部契约，不复述代码。需要保留的说明注释标注 `~keep`，由 `scripts/check_uncomment.py` 全仓变更行门禁守护（豁免理由见 `.uncomment.toml`）。
- **核心领域概念统一用 `[[术语]]`**：`llmanspec/glossary/` 保持极简 8 词（`[[Thread]]`、`[[Session]]`、`[[Fact]]`、`[[EphemeralDelta]]`、`[[ContextEpoch]]`、`[[EpochRollup]]`、`[[EpochManifest]]`、`[[DecisionGate]]`）。文档、规格与说明注释描述这些核心概念时优先使用 `[[术语]]` 记号，规划前先运行 `llman-sdd glossary list` 核对边界，避免认知漂移。

## 命令与验证

门禁分两级，耗时递增：

| 级别 | 入口 | 内容 |
|---|---|---|
| **Layer 1** 内环 | `just qa-quick` | `prek` 秒级：fmt 写入 + 全部 `scripts/check_*.py` + `llman-sdd validate` |
| **Layer 1** 增量 | `just test-changed` | 只跑当前 diff 触及的 crate 及其依赖方 |
| **Layer 2** 终闸 | `just qa` | 快闸 + 全量 clippy + workspace 测试 + doc check/test |

每次 commit / push 走 Layer 1；开 PR 前跑 Layer 2，CI 拆分为快速前置（`static` / `test-changed` / `app`）与最终全量兜底（`qa`）。新机器先 `just setup`。组成以 `justfile` 为 SSOT，本文件不枚举；`scripts/check_*.py` 由 `just static` glob 接线，新脚本自动加入。`app/` 的 nsh 检查走 `just app-check` / `just app-test`，不并入 `qa`（nsh CLI 不是 Rust 工具链的一部分）。

## 测试

单测管纯数据与组件边界，集成测试管跨 crate 编排；不为覆盖率堆量。测试不得污染进程级全局：不 `set_var` 工作区环境键、不写死 `/tmp` 路径、不用 `thread::sleep` 做时序（`scripts/check_test_discipline.py` 卡）。人跑的真实环境探针统一 `lab_` 前缀，不进 `just qa`。

## 提交与协作

- Conventional Commits；开 PR 前 `just qa`。
- SDD 礼仪提交用 `chore(sdd):` / `docs(sdd):`；`change archive` 收口用 `archive(sdd): <id>`。
- 动代码前读相关代码，沿目录树遵循最近的 `AGENTS.md`；不顺手改无关代码。
- 目标不清先对齐范围。

## Worktree 并行开发

同 crate 的不同 worktree 不得共用 `CARGO_TARGET_DIR`（fingerprint 不区分绝对路径）。Linux 链接走 mold。

## Skills

团队规范总入口是 `xylitol-dev`（门禁 / 测试分层 / 提交协作 / 工具链 / 观测）。SDD 流程按 hub 分工（specs / studio / change / review / autopilot），命令行为见 `llmanspec/config.yaml`。skill 目录自动发现，勿在此维护清单。

## 编写与维护 AGENTS.md

`AGENTS.md` 是稳定操作边界，不是 README / 进度板：只收硬约束、稳定原则、宽泛索引。易腐细节以代码 / skill / spec 为 SSOT，此处至多留指针。落点：全仓规则进根；目录边界进该目录；多步 how-to 进 skill；临时笔记进 `*.tmp.md`。
