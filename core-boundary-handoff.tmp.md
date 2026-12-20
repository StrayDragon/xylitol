# xylitol core / SDK 边界交接

| 项 | 内容 |
|---|---|
| 更新时间 | 2026-12-20（Asia/Shanghai） |
| 分支 | `docs/core-boundary-map` |
| 用途 | 跨 macOS / Linux 主机交接：只读本文件即可恢复目标、已核实结论、调研资料与下一步，不必重复做协议调研 |
| 范围 | **非客户端**——只覆盖核心后端与 SDK 维护面；TUI / CLI 等客户端及其呈现细节不作为 core 不变量 |

> [!NOTE]
> 仓库 `.gitignore`（`:13-15`）忽略 `*.tmp.md`（会话临时笔记默认不入库）。按用户 2026-12-20 跨主机交接要求，本文件在 `docs/core-boundary-map` 分支上 `git add -f` 跟踪。它是**交接快照**，不替代 live spec 或正式 change research；后续若将长期调研提升为 change / deferred proposal，请将耐久部分迁入对应 `research/`。

**快速导航**：[§0 摘要](#0-一分钟摘要) · [§1 原则](#1-已确认原则与目标) · [§2 已落盘改动](#2-本轮实际落盘的改动) · [§3 主流程图](#3-core-主流程review-用) · [§4 源码审计](#4-源码与规格证据审计核实) · [§5 协议调研](#5-官方协议调研快照截至-2026-12-20) · [§6 校验记录](#6-已运行校验与证据2026-12-20) · [§7 跨主机恢复](#7-跨主机恢复步骤) · [§8 待决与下一步](#8-待决与下一步) · [§9 外部来源](#9-外部来源索引官方优先) · [§10 术语](#10-术语)

---

## 0. 一分钟摘要

- **已确认路线**：将核心做成客户端无关、传输无关、协议实现无关的稳定执行面；界面 / 前端 / 主题 / 本地交互是高频变量，外部协议 / 模型方言 / SDK / 传输栈是适配器变量。
- **本轮已落盘（live spec）**：
  1. 重写 `agent-core` 单轮次主图：补齐 `Host 请求接纳`（跨进程产品路径）与单写者 `驱动会话Actor` 入口边界（同进程嵌入可直达），将错误的 TUI 出口改为 `事件投影与出口`（Host，输出 `XyEvent` 领域流，不含渲染）。
  2. 新增独立 capability `architecture-core-boundary`：用 `@flow` / `@nodes` / `@decision_table` 表达“核心—SDK 端口—扩展适配—外部能力”分层与变化落点裁决。
  3. 更新 `ARCHITECTURE-INDEX.md` 顶部权威入口说明；在 `scripts/check_crate_graph.py` 顶部增加 3 行纯注释图谱锚点。
- **明确未做**：未迁移或删除既有 core specs 中的 TUI 专属条款；未修完已发现的过期规则；未创建 deferred proposal；未实现任何 ACP / MCP Apps / OAR / NSH 适配器。
- **当前阶段**：本轮 spec 与图改动已完成校验及独立 review 返修；后续是否拆分 TUI 条款、修复过期规格、为未来适配器立 deferred proposal 仍待确认。校验证据见 [§6](#6-已运行校验与证据2026-12-20)。

## 1. 已确认原则与目标

用户目标：在当前 specs 中用 [[图谱标签]]（`graph tag`）梳理 core 后端 / SDK 逻辑概览并合理补充；逐步放弃自建 TUI 库；未来可能由 NSH / TSX + nshm / nshpkg 提供客户端层；保持核心稳定，为最新 MCP（含 MCP Apps）、ACP、OAR 兼容面与 SDK 迁入做内聚准备。

### 不变量 / 变量分层

| 面 | 归属 | 判断标准 |
|---|---|---|
| 长期不变量（低变动、高代价） | core / 稳定 SDK | 会话聚合、turn 提交边界、单写者、上下文投影、工具批、权限终裁、收束 / 压缩、持久化、领域事件语义 |
| 高频客户端变量 | client / UI 适配层 | 呈现、布局、主题、输入、键位、本地编辑、滚动、交互状态、前端框架（如未来 TSX / nsh） |
| 外部驱动变量 | 独立 adapter / plugin | 模型方言、工具 / 资源协议、外部 agent / client 协议、外部 SDK、传输栈、存储 / 观测实现 |
| 传输 / 接入变量 | host ingress 适配层 | 跨进程产品协议、同进程嵌入入口、编码 / 监听实现 |

### 硬边界

- 核心主干和 SDK **不得**依赖具体客户端、渲染器、传输栈或厂商 / 协议 SDK。
- 客户端只经产品应用协议或嵌入契约提交命令、消费领域事件，**不得**把 UI 状态写进核心状态机，也**不得**成为授权终裁者。
- 稳定 SDK（`xylitol-plugin-sdk`）只承载共享词表、端口、注册表、生命周期契约、纯数据 / 纯函数与轻量观测埋点语义；HTTP 栈、协议实现与厂商 SDK **不得**进入 core 或 `xylitol-plugin-sdk`。
- 模型、工具、外部插件、存储 / 观测等外部实现必须由独立适配器经既有端口、注册表、服务或领域事件接入，将外部形状翻译为领域语义；核心**不得**为单一协议或厂商增加特判。
- **不把未交付方向写成现行 live spec 的硬要求**，也不预埋 `XyAcp` / `XyOar` 等空壳。

## 2. 本轮实际落盘的改动

### 2.1 `llmanspec/specs/agent-core/agent-core.feature`

- **锚点兼容**：保留 `@req:r3382` 与原场景名 `单轮次主流程` / `主干节点`（已有代码锚点在 `crates/xylitol-runtime/src/agent/runtime/react/mod.rs:499-500`，未破坏）。
- **purpose 更新**：改为客户端无关的核心主干概览。
- **主图 9 个实体节点**（不超过 5–9 上限）：`Host 请求接纳`（仅跨进程产品路径）、`驱动会话Actor`、`会话聚合装配`、`轮次用例`、`模型消息层`、`工具执行服务`、`收尾策略`、`会话仓储`、`事件投影与出口`。
- **双入口共用主干**：
  - 跨进程产品调用 → `Host 请求接纳` → `驱动会话Actor`
  - 同进程嵌入调用 → 直接 `驱动会话Actor`（不经过 `Host 请求接纳`，不要求占监听或会话槽）
- **新增入口节点说明**：
  - `Host 请求接纳`：跨进程产品入口；信封解析后的会话槽、幂等准入、journal 与队列唤醒；不含客户端键位或渲染状态。
  - `驱动会话Actor`（Driver Actor）：所有轮次共用的单写者入口；单会话信箱按序受理、命令回复顺序由 Driver Actor 持有；不展开 ReAct 内部步骤。
- **修正出口语义**：将旧 `事件出口适配器`（执行方 `client`、`XyEvent → UI`、引用 `@req:r1180#忙碌相位推进`）改为 `事件投影与出口`（执行方 `host`）：`XyEvent` 领域流经 Host 投影到 journal / 广播，或由进程内调用方消费；客户端渲染不在核心。移除了 `已渲染` 终态与 `r1180`（`app-tui-bridge`）引用。
- **保留既有下钻锚点**：`r3312#会话消息投影推进`、`r1151#工具批窗口推进`、`r1408#轮次收尾压缩分流推进`、`r3210#会话图边落盘推进`。未复制已降级的槽生命周期 / MCP 租约图（见 `DEMOTED-GRAPHS.md`）。
- **退出分支兼容**：保留 `[结束:成功]` / `[结束:失败]`，与父域 `architecture-system-map` `r3421` 对子图出口的覆盖检查相容。

### 2.2 新 capability：`architecture-core-boundary`（`r3427`）

文件：`llmanspec/specs/architecture-core-boundary/architecture-core-boundary.feature`。规则 `核心与变量边界` 将 [§1](#1-已确认原则与目标) 原则固化为现行架构契约，包含三张图：

1. **`@flow` 核心适配边界推进**：
   - 两条入口：跨进程产品调用 → `协议适配`；同进程库调用 → `嵌入适配`。
   - 两者规范化后进入 `核心主干`。
   - 需要可替换能力时：`核心主干` → `SDK 端口` → `扩展适配` → `外部能力` → 返回领域结果。
   - 成功出口为 `[结束:领域事件]`（不含 UI 渲染）；子图出口名 `成功` / `失败` 已在 `核心主干` 节点分支覆盖（满足 N6 校验）。
2. **`@nodes` 核心边界节点**：`协议适配`、`嵌入适配`、`核心主干`（引用 `@req:r3382#单轮次主流程`）、`SDK 端口`、`扩展适配`、`外部能力`；每个节点均填写执行方、人类说明与完成标准。
3. **`@decision_table` 变化落点裁决**（两个独立输入维度）：

| 改变跨客户端语义 | 绑定外部协议或呈现 | 落点 |
|---|---|---|
| 是 | 否 | 核心与稳定 SDK，先补行为合约 |
| 是 | 是 | 核心先定语义，外部实现归独立适配器 |
| 否 | 否 | 既有配置、注册表或端口扩展 |
| 否 | 是 | 客户端或协议适配层，不进入核心状态机 |

### 2.3 其他文件

- **`llmanspec/specs/ARCHITECTURE-INDEX.md`**：顶部改为清晰的权威入口说明（core 主流程以 `agent-core` 为准，SDK / 适配边界以 `architecture-core-boundary` 为准，`architecture-system-map` 仍为 L0 / L1 能力域索引，TUI / client 不进入 core 主图）。
- **`scripts/check_crate_graph.py`**：在 docstring 后新增 3 行纯注释锚点（`r3427#核心适配边界推进`、`#核心边界节点`、`#变化落点裁决`），无行为改动，供 graph anchor strict gate 识别。锚点仅为存在 / 匹配的软绑定；该脚本只守已列出的 `xylitol-*` crate 边，不证明上述边界规则语义或任意未列依赖。
- **`core-boundary-handoff.tmp.md`**（本文件）：根级交接快照，按跨机交接要求 `git add -f` 跟踪，不替代正式 change research。
- **`.tmp/core-boundary-ledger.md`**（仅本机，被 gitignore 忽略）：开发过程账本；跨机恢复以本文件为准。

### 2.4 本轮明确未做

- 未将 TUI 专属条款从 core specs 迁移或删除（清单见 [§4.3](#43-tuiclient-耦合清单候选后续拆分未动)）。
- 未修复过期规则（清单见 [§4.2](#42-已核实但尚未修的旧规则)）；其中多项属独立 bug 或行为变更，不宜与主图补充混修。
- 未新建 `llmanspec/changes_deferred/<id>/` 或 active change；未来适配器调研与建议分别见 [§5](#5-官方协议调研快照截至-2026-12-20) 与 [§8](#8-待决与下一步)。
- 未修改源码行为、未新增 Rust / TS 依赖、未实现 MCP Apps / ACP / OAR / NSH 适配器。

## 3. Core 主流程（review 用）

与 `agent-core.feature` 的双入口与早退分支对齐：

```text
[开始]
  ├─ 跨进程产品调用 → Host 请求接纳（信封解析后的会话槽、幂等准入、journal/队列唤醒）
  │                    ├─ 准入拒绝 → [结束:失败]
  │                    └─ 会话槽就绪且获准 ─┐
  └─ 同进程嵌入调用 ─────────────────────────┤
                                             ▼
                                      驱动会话Actor（Driver Actor：会话信箱串行、单写者）
                                             ▼
                                       会话聚合装配（会话 / prompt / store）
                                        ├─ 绑定失败 → [结束:失败]
                                        └─ 绑定成功 ▼
                                         轮次用例 ⇄ 模型消息层（AgentMessage → 模型消息投影）
                                                  ⇄ 工具执行服务（并发窗口 / 工具批）
                                             ▼
                                         收尾策略（收束 / 压缩分流）
                                             ▼
                                         会话仓储（会话树 / 落盘）
                                             ▼
                                       事件投影与出口（XyEvent 领域流 → Host wire/journal/广播，
                                                      或进程内调用方消费；不含客户端渲染）
                                             ▼
                                        [结束:成功]
```

关键点：

- `XyDriver` 返回 `EventStream<XyEvent>`；Host 经 `xylitol-wire` 做事件映射，再写 journal / 广播。客户端渲染不是 core 步骤。
- `XyEventSink` 是侧路生命周期出口（例如 compaction），不是多 client turn 总线；turn 事件走 `XyDriver::run` 返回的流。
- 工具批、上下文投影、收尾压缩、会话图落盘继续下钻既有子图，不在主图重复展开。

## 4. 源码与规格证据（审计核实）

### 4.1 实际提交链（为什么主图要加两个前置节点）

- **产品入口与接纳**：信封先在 `crates/xylitol-serve/src/occupancy/envelope.rs:12-31` 解析，再进入 `dispatch_request`；`crates/xylitol-serve/src/occupancy/host.rs:2097-2188` 的 `HostState::handle_unary` 取 session 槽、做幂等准入后分发；写命令由 `dispatch_writer_unary`（`:2516-2617`）解析为 `Command` 交给 Driver。
- **组合根与物化**：kernel 在 `crates/xylitol-kernel/src/builtins.rs:20-40` 注册官方插件；Host 启动后经 `boot_ctx` 构造端口与 occupancy factory（`crates/xylitol-kernel/src/occupancy/runtime.rs:153-209`），再按会话物化 Driver（`crates/xylitol-kernel/src/occupancy/factory.rs:127-158`）。
- **驱动契约与领域事件出口**：`crates/xylitol-runtime/src/driver/proto.rs:17-42` 定义 `XyDriver`；领域事件 `XyEvent` 定义在 `crates/xylitol-plugin-sdk/src/lifecycle.rs:87`（经 `xylitol-plugin-sdk/src/lib.rs:84` 与 `crates/xylitol-runtime/src/driver/types.rs:54` 再导出）。Host 用 `xylitol_wire::event_to_wire` 转产品事件并写 journal / 广播（`crates/xylitol-serve/src/occupancy/host.rs:735-765`）。
- **旧主图偏差（已修）**：旧 `agent-core` 从“用户提交 → 会话聚合装配”起笔，把出口归给 `client`，并引用 `app-tui-bridge` 图 `r1180`（`app-tui-bridge.feature:13,27`），属 TUI 耦合泄漏，无法作为多客户端 / SDK 主干。
- **相关旧偏差（未修）**：旧 `architecture-system-map` 的 `Host → 信封非法 → Protocol`（`architecture-system-map.feature:27-29`）与真实“serve 先解析信封再进 Host dispatch”顺序不符，仅记录为后续候选。

### 4.2 已核实但尚未修的旧规则

1. **AgentMessage 词表落点过期**
   - 规格：`llmanspec/specs/agent-llm-projection/agent-llm-projection.feature:8,15` 写“AgentMessage 物理模块位于 protocol 根、由 agent 提供并再导出”。
   - 代码：`AgentMessage::Llm/Env` 实际在 `crates/xylitol-plugin-sdk/src/message.rs`，投影在 `crates/xylitol-plugin-sdk/src/llm_project.rs`；runtime 只做 `pub use`（`crates/xylitol-runtime/src/agent/llm_project.rs:1-3`）。`protocol` 的 `message.rs` 是 RPC 信封 / 负载。
   - 处理：可在文档修复批次更新规格描述。

2. **端口归属过期**
   - 规格：`agent-runtime.feature:51-61`（`r1055` / `r1056`）写 `AgentBuilder` 依赖 protocol 端口、protocol 提供 `SessionStore` / `EventSink`。
   - 代码：`crates/xylitol-runtime/src/agent/builder.rs:8-17` 直接依赖 SDK 端口，导出在 `crates/xylitol-plugin-sdk/src/lib.rs:124-136`；`XyEventSink` 仅是侧路生命周期，不是多 client turn 总线（`src/AGENTS.md:94`）。
   - 处理：可在文档修复批次更新。

3. **MCP transport 描述冲突**
   - 规格：`infra-mcp.feature:15-16`（`r1447`）仍写至少支持 `Stdio` 与 `Sse/url`；同文件 `r3239` 已写对（`stdio/http/custom`）。
   - 代码：`plugins/xylitol-official-plugin-mcp/src/config.rs:263-283` 仅支持 `stdio/http/custom`，`sse` 明确拒绝并提示使用 Streamable HTTP。
   - 处理：可在文档修复批次对齐 `r1447`。

4. **MCP 多分片保真规则与实现不一致**
   - 规格：`infra-mcp.feature:93-105` 要求多分片不被拍平。
   - 代码：`McpToolAdapter` 把 `call_tool` 返回的整个 JSON 序列化为单段文本（`plugins/xylitol-official-plugin-mcp/src/client.rs:1838-1856`、`adapter.rs:77-95`），截断器只看单段 `[Text]`（`truncate.rs:58-68`），分片结构已丢失。
   - 影响与处理：直接影响未来 MCP Apps / 富内容；需另立 change 修复实现，不得写成“已支持”。

5. **Host 启动入口描述过期**
   - 规格：`server-core.feature:14-20`（`r1794`）写 `app::server` 经 `Kernel::boot(Host)`。
   - 代码：`crates/xylitol-kernel/src/occupancy/subcommand.rs:24-37` 实际走 `occupancy::runtime::start`（`:56-76`），内部为 `boot_ctx` + `resolve_assembly` + `build_ports`（`:153-209`）。
   - 处理：可在文档修复批次更新。

6. **MCP `server/discover` 实现状态（部分交付）**
   - 代码：`plugins/xylitol-official-plugin-mcp/src/client.rs:697-735` 的 `spawn_probes` 已真实调用 `peer.discover`，并于连接末尾 `:606` 启动，因此**异步 probe 已交付**。
   - 缺口：目前仅将结果存入 `HashMap<String, CapabilityProbe>`，TTL 直接记 `discovered.ttl_ms`；未见按 connection key 缓存、TTL 夹取（60s–1h）与 legacy 回退的完整实现。
   - 结论：`r3271` 应标为“异步部分已实现；缓存键 / 夹取 / 回退待核对”，不能笼统说“未交付”。

7. **TUI 条款夹带**
   - `server-core` `r2894`（`server-core.feature:681-688`）：把 Host `session_busy` 与 TUI Enter 键位映射写在一起。
   - `agent-tools` `r1152`（`:606-612`）：命名为 `ask-tui-only-builtin`，但 Host 物化任意 writer 时都会装 ask gateway（`crates/xylitol-serve/src/occupancy/host.rs:1551-1575`）。
   - `agent-tools` `r3262`：通用 `details` 契约夹带了 TUI 渲染场景。

### 4.3 TUI / client 耦合清单（候选后续拆分，未动）

| Spec | 涉及条款 | 核心侧应保留 |
|---|---|---|
| `agent-core` | 旧出口 `r1180`、`client` 执行方、`已渲染` | **本轮已修** |
| `infra-mcp` | `r1452`（UI / 启动非阻塞）、`r3275`（TUI prompt + ChoicePrompt + editor）、`r3276`（editor tray / `@mcp` 补全 / 快捷键）、`r3279`（TUI elicitation 表单槽）、`r3270`（TUI OAuth URL / 同意 / 取消显示）等 | 连接、发现、工具表冻结、租约、授权状态语义 |
| `agent-todo` | `r1129`、`r3051`、`r3052`、`r1130` 等待办栏渲染 / 按键条款 | todo 数据模型、latest-wins、出站投影与事件 |
| `agent-tools` | `r1152` 的 TUI-only 命名 / 注入结论、`r3262` 的 TUI 渲染验收步骤 | Host 侧 `details / error_kind` 通用契约 |
| `runtime-config` | `r1736`、`r1739` 等 TUI 专属配置 | 通用配置分层与注册表语义 |
| `layer-architecture` | `r1513`、`r1516` 等旧 TUI 会话树 / 消费语义 | 分层依赖方向 |

**处理原则**：客户端呈现、输入、键位与局部 UI 流程留在或迁至 client specs；core 只保留协议 / 状态 / host-side 契约。拆分会牵动 BDD 绑定与测试，须独立 change / 批次执行。

## 5. 官方协议调研快照（截至 2026-12-20）

### 5.1 本地浅克隆与版本基线

本地浅克隆位于 `../`（研究资料，非仓库依赖）：

| 对象 | 本地路径 / 远端 | 本地 HEAD | 备注 |
|---|---|---|---|
| ACP | `../agent-client-protocol` · <https://github.com/agentclientprotocol/agent-client-protocol> | `0514d64fa228df0b9def0446829d49046fc2e0f4`（2026-12-16） | README / 规范 / 代码 |
| MCP Apps | `../mcp-ext-apps` · <https://github.com/modelcontextprotocol/ext-apps> | `28501ce9f6db6f3adf170915ebdbb2dac6915da3`（2026-12-20） | stable 与 draft 都在仓内 |
| MCP core | `../mcp-specification` · <https://github.com/modelcontextprotocol/modelcontextprotocol> | `4f01812225e7f3862d9ebf19de6b8e173e253102`（2026-12-18） | schema / docs / seps |
| OAR | `../oar` · <https://github.com/botiverse/oar> | `19ccd9a`（v0.131.0，2026-11-25） | **旧浅克隆**；最新为 npm / GitHub `0.155.4`（2026-12-17），需再拉取 |

官方版本快照：

| 对象 | 截至 2026-12-20 可确认状态 |
|---|---|
| NSH | 文档站 v0.10.1；GitHub Release 2026-12-18 |
| MCP core | 修订 **2026-07-28**；前一版 2025-11-25 |
| MCP Apps | stable 规范 **2026-01-26**；另有 draft；SDK v2.2.0（2026-12-16） |
| ACP | 稳定 wire 协议 **1**；schema artifact `1.39.0` 与 v2 Preview `2.0.0-beta.8`（2026-12-16） |
| botiverse/oar | **0.155.4**（2026-12-17）；0.x 迭代快；TS / ESM-only、Node 24+ |

### 一表速览：各协议 / 方案对 xylitol 的定位

| 对象 | 本质 | 建议落点 | 是否进 core / `xylitol-plugin-sdk` |
|---|---|---|---|
| NSH / nshm / nshpkg | Native UI 运行时、Rust 构建模块、JS 扩展包 | 客户端 / UI 嵌入端（仅经窄 `nsh.host` API） | 否 |
| MCP core（2026-07-28） | 无状态工具 / 资源 / prompt 协议 | 继续留在官方 MCP 插件（`rmcp`） | 否 |
| MCP Apps | `io.modelcontextprotocol/ui` 宿主沙箱 UI 扩展 | 独立 Host UI 适配器（无 iframe 客户端回退纯文本） | 否 |
| ACP | Agent ↔ Client 跨进程协议（v1 稳定 / v2 Preview） | 独立 ACP 适配器（v1 优先，v2 门控试验） | 否 |
| OAR（botiverse/oar） | TS/Node coding-agent runtime 编程接口 | 独立 TS/Node 兼容适配器 / 桥接进程 | 否 |

### 5.2 NSH / nshm / nshpkg（不是 agent client/server 协议）

- **定位与打包形态**：NSH 是可嵌入的 Native UI 运行时 / 框架（甚至能以 ratatui 为 TUI 后端）。应用用 TSX；Rust 关键能力经 **nshm**（crates.io / Git crate 或带版本标签的 TSX 模块，`nsh add` 安装、`nsh.lock` 锁定，编译进宿主或打入 bundle）提供。
- **nshpkg 边界**：`nsh publish` 生成的单个 JS / TSX 模块文件，可替换已有模块或添加页面 / 工具 / 菜单。**不含 Rust、不能更新 Rust / 运行时**；可带签名，但签名不赋予任意权限，受应用 `capabilities` 限制。扩展包也是 nshpkg，与应用同引擎 / VM、同等权限；需隔离时用嵌入的小应用。
- **Host 接口**：官方文档未见 nshm / nshpkg 的 client / server RPC 或会话协议。明确边界是 **`nsh.host`**：`host.call(name, args)` / `host.post` / `host.on`（Rust 对应 `host_call` / `host_post` / `on_host_event`），JSON 参数，受 `capabilities.host` 与宿主授权约束。NSH 自带的 MCP 服务器用 MCP Apps 展示交互预览，属于 NSH 产品功能，不代表 nshm / nshpkg 是 agent 协议。
- **对 xylitol 的落点**：NSH / TSX 属于客户端 / UI 变量面；nshm / nshpkg 不能进入 `xylitol-plugin-sdk` 或 agent 插件系统。若未来托管 NSH，仅经窄 host API 暴露受控命令与事件，逐项 allow capabilities；不把 `XyDriver`、会话存储、凭据或整个环境暴露给 nshpkg JS。UI 沙箱不能替代 host / core 的 session、trust、permission 终裁。

来源见 [§9 NSH](#9-外部来源索引官方优先)。

### 5.3 MCP core（2026-07-28 无状态化）

- **核心变化**：
  - 删除协议级 session 与 `Mcp-Session-Id`；list 端点不再按连接变化；跨调用状态改由 server 签发、通过普通工具参数传递的 handle 表达。
  - 删除 `initialize` / `notifications/initialized` 握手；每请求在 `_meta` 携带 `io.modelcontextprotocol/protocolVersion` 与 `clientCapabilities`；server 必须提供 `server/discover`。
  - `subscriptions/listen` 取代旧 HTTP GET 与 resource subscribe / unsubscribe；变更通知带 `subscriptionId`。
  - server 不再直接向 client 发 roots / sampling / elicitation 请求，改为 `InputRequiredResult` + client 重试的 MRTR 多轮请求；所有结果带 `resultType`。tasks 移出 core 成为官方扩展 `io.modelcontextprotocol/tasks`；roots / sampling 标记 deprecated。
  - 角色仍为 Host → 多个 Client（一 Client 对一 Server），Host 负责权限、生命周期、用户同意与上下文聚合。扩展标识为 `{vendor}/{extension}`（Experimental → Beta → Stable），client 每请求声明、server 在 discover 声明。
- **本仓现状**：根 `Cargo.toml:111` 声明 `rmcp = "3.5.1"`，`Cargo.lock:4953-4954` 解析为 **3.8.0**，启用 stdio 与 Streamable HTTP；`plugins/xylitol-official-plugin-mcp/src/client.rs:709` 调 `peer.discover`，`plugins/xylitol-official-plugin-mcp/src/subscription.rs` 用 `subscriptions/listen`；工具 / 资源 / prompt 适配到 `XyTool`。**尚无 MCP Apps UI 资源渲染、`ui/*` 桥或扩展能力表；未跑协议一致性测试，不能宣称完整符合 2026-07-28。**
- **待核对风险**：MCP Apps stable（2026-01-26）示例仍以 `initialize` 描述扩展协商，与 MCP core 2026-07-28（无 `initialize`）如何组合，官方资料尚无一致证据。完成 SDK / schema 互操作测试前，**不得写入 live spec**。

来源见 [§9 MCP](#9-外部来源索引官方优先)。

### 5.4 MCP Apps（UI 宿主扩展）

- **定位与资产**：扩展 ID `io.modelcontextprotocol/ui`（stable 2026-01-26），可选扩展、须显式协商，不是 TUI / NSH 渲染协议。普通 MCP tool 的 `_meta.ui.resourceUri` 指向预声明 `ui://` resource（MIME 限 `text/html;profile=mcp-app`，resource `_meta.ui` 带 CSP 与 permissions 声明）。Host 侧 AppBridge 与 View 侧 App 是两条独立 JSON-RPC 连接，View 不直连 MCP Server；不支持扩展的 Host 仍返回普通工具文本（渐进增强）。
- **消息流**：发现 tool / resource → Host `resources/read` 读取 UI 资源 → 在沙箱 iframe 渲染 → View→Host `ui/initialize` / 返回上下文与能力 / `ui/notifications/initialized` → Host 推送工具输入 / 结果（可流式）→ View 可请求 tool call / resource read、`ui/message`、更新 model context、打开链接、调整 display mode / 尺寸 → Host 代理、审计并按策略处理 → teardown。Host→Server 走正常 MCP，Host↔View 走 JSON-RPC 2.0 over `postMessage`，两条通道不得合并。
- **安全边界**：View 运行于受限 sandbox iframe，不能访问 Host DOM / cookie / storage；跨边界通信均经可审计 `postMessage`；Host 阻断未在 `_meta.ui.csp` 声明的域（`connectDomains` / `resourceDomains` / `frameDomains` / `baseUriDomains`）；camera / mic / geolocation / clipboard 仅为请求，Host 可拒绝；第三方 server 不直接提供 iframe 文档；仍需控制 CPU / 内存并防范社会工程。
- **Draft 新增（非 stable，禁写活规格）**：WebMCP 互操作、View state（`ui/set-view-state`）、tool `_meta.ui.entrypoints`、resource display modes；v2.2.0 弃用旧 `appCapabilities` 声明。
- **对 xylitol 的落点**：HTML / iframe / CSP / `postMessage` 属于 Host / client UI 适配面，不得塞进核心 ReAct 状态机或 `XyEvent` 闭集。核心保留工具、权限、并发与会话写入权；未来适配器输出客户端中立的 UI 资源引用 / 宿主能力描述，View 发起的工具调用与 message 须重新走核心工具 / 权限 / 输入语义；无 iframe 客户端宣告不支持并回退普通文本。

来源见 [§9 MCP Apps](#9-外部来源索引官方优先)。

### 5.5 ACP（Agent Client Protocol）

- **版本与传输**：**稳定 wire 协议为 1**，经 `initialize.protocolVersion` 与能力协商确定；Rust 分高层 `agent-client-protocol` 与低层 `agent-client-protocol-schema`（crate / schema 版本不等同 wire 版本）。截至 2026-12-16：schema artifact `1.39.0` 与 v2 Preview `2.0.0-beta.8`；`ProtocolVersion::LATEST = V1`；v2 需 `unstable_protocol_v2` feature 且未冻结，建议 opt-in 并保留 v1。目前规范唯一定义的传输是 **JSON-RPC 2.0 over stdio（按换行分帧）**；v2 禁 batch，须 UTF-8、有序；远程 Streamable HTTP / WS 仍为 RFD。
- **生命周期与 v1/v2 差异**：
  - 流程：`initialize` 协商 → 认证 → `session/new` 或恢复（v1 `session/load` / `resume`；v2 `session/resume`）→ `session/prompt` → `session/update` 流式状态 / tool 更新 / 权限请求 → `session/cancel`。
  - Turn 边界：v1 的 prompt response 结束 turn；v2 的 prompt response 仅确认消息已插入（返回 `messageId`），完成由 `state_update` 的 idle / `stopReason` 表示，background activity 可继续。
  - 能力差异：v2 移除 v1 的 client fs / terminal / session mode API，改由 Agent-owned terminal（仅展示）与 Client 提供的 MCP servers 承担。v1 的 `fs/read_text_file`、`fs/write_text_file`、`terminal/*`、`session/request_permission` 为可选 Client 能力，使用前须查 capabilities。
- **工具与权限**：`session/update` 的 tool call upsert 以 `toolCallId` 为键（含 name / kind / status / content / locations / rawInput / rawOutput）；权限走 Agent→Client 的 `session/request_permission`；tool metadata 仅为展示信息，**不授权限**。Agent 可创建 child subagent session，Client 不创建。
- **本仓现状**：无 ACP 实现与现行规则；`changes_deferred/c2943-add-resourcelink-agent` 的研究提到 ACP / ResourceLink。适配器需自持 stdio 进程、版本分支、`sessionId` 映射、权限选项编码、Client fs/terminal 代理（仅 v1）、client-provided MCP servers、子会话与取消。
- **对 xylitol 的落点**：
  - 作 ACP Agent：适配器将 ACP 生命周期 / 能力 / 权限翻译到 `XyDriver` / `XyEvent` / 会话与权限语义。现有全局配置式 MCP 管理不足以表达 ACP session 传入的 MCP servers / cwd，需会话级外部资源绑定。**不得**把 ACP 方法塞进产品 `xylitol-protocol` 的 Command / REGISTRY，也**不得**把 `session/prompt` RPC 完成等同于核心 `AgentEnd`。
  - 作 ACP Client 驱动外部 agent：另建独立 adapter / runtime，不把外部会话硬塞进当前单活动会话的 `XyDriver`。
  - v1 为当前可维护目标；v2 仅作独立试验与 feature / 版本门控，不写现行必须。官方 Rust SDK 只留 adapter / 组合根，不进核心词表。

来源见 [§9 ACP](#9-外部来源索引官方优先)。

### 5.6 OAR（botiverse/oar，Open Agent Runtime）

- **定位与版本**：面向 coding-agent runtime 的 provider-independent 编程接口（TS / pnpm 生态，`@botiverse/oar`），统一驱动 Claude Code、Codex、Cursor、Pi、DSH 等 harness。**不是 wire 协议**；TS / ESM-only、Node 24+、Apache-2.0。最新 **0.155.4**（2026-12-17），0.x 节奏快；spec 自述 SHIPPED，但兼容承诺需实测与 pin 版本。
- **契约要点**：
  - `Runtime` 声明能力、安装 / 认证 / 模型与会话入口；`Session` 为有序、可恢复、自归因的 record stream。
  - raw records 分 frame / request / response，带单调 `seq`、session graph、`agentPath`；`Session.events()` 是扁平投影，`rawEvents()` / `records()` 保留原始帧。Host 负责 policy / storage / scheduling / presentation。
  - 兼容按能力声明（可选成员、typed acceptance / rejection、`UnsupportedOptionError`、refused session options）；未观察到不得推断成功；部分子 agent 关系仍 opaque / 未验证。
  - resume 打开新 stream（seq 0）并保留 runtime-native 会话身份，不复用原 stream 旧 seq。
  - OAR 内部对多个 runtime 复用 ACP，但 **OAR ≠ ACP**。已有 DeepSeek Harness adapter，并非 xylitol。
- **同名异义提醒**：IETF `draft-malhotra-scitt-oar-01` 为 **Open Action Record**（审计证据 / SCITT），与 botiverse/oar 无关；若需求指 IETF 版须另做调研。
- **对 xylitol 的落点**：做独立 **OAR compatibility adapter**（TS / Node 包或桥接进程），经 xylitol host 协议 / 会话 API 暴露 `Runtime` / `Session`；**不得**把 OAR TS 类型塞进 Rust core 或 plugin-sdk。当前 host `seq` / journal 与 OAR `seq` / cursor 不等同，适配器必须定义映射，不得混用。

来源见 [§9 OAR](#9-外部来源索引官方优先)。

### 5.7 多个协议共同指向的“未来 seam”（均未交付）

以下仅作 deferred proposal / research 候选；**只有出现真实第二个消费者时**才以 change 升格，当前不得预埋空壳：

1. **语义能力声明 / 协商快照**
   - 现状差距：现有 `CapabilityKind` 只服务会话工具 / MCP server 启停（`crates/xylitol-plugin-sdk/src/session/capability.rs`），不等同协议能力协商。
   - 候选语义：记录语义、范围（host / session / tool）、来源、支持 / 不支持 / 未知、拒绝原因、失效时机。
2. **统一待决策 / 审批交互**
   - 现状差距：现有 `AskUserGateway` 是自由问答，不等同 MCP elicitation / ACP `request_permission` / OAR approvals。
   - 候选语义：请求方、session / turn / tool-call 关联、可读描述、可选项、最终决定、取消 / 超时、审计；记住选择的策略由核心拥有。
3. **规范化工具调用事实模型**
   - 现状差距：现有 `XyEvent::ToolExecution*` 以字符串为主，难以直接表达 ACP v2 upsert 或 OAR tool 生命周期。
   - 候选语义：`toolCallId`、来源 / 服务器 / 会话绑定、输入 / 进度 / 内容或 diff / 终端引用 / 终态 / 错误 / 取消（映射与 wire 细节归适配器）。
4. **会话级输入与后台工作语义**
   - 现状差距：现有 `AgentStart` / `AgentEnd` 是 turn 提交边界，不等同 ACP v2 / OAR 的会话级生命周期。
   - 候选语义：区分“prompt 已接收”与“turn 已结束”，包含输入身份、队列 / 撤回 / steer / cancel、foreground / background、可恢复 record / cursor。
5. **每会话外部资源绑定**
   - 现状差距：现有 MCP 为进程配置驱动。
   - 候选语义：ACP client 提供的 MCP servers、workspace roots、凭据、工具 / fs / terminal 代理的作用域与清理（传输与生命周期仍归 MCP / ACP 插件）。

**其他放置原则**：

- MCP 适配器继续留在官方 MCP 插件（`rmcp`）；MCP Apps Host UI 适配器单独建设；若未来充当 MCP Server，另立 server adapter。
- OAR adapter 为 TS / Node 桥接层或独立进程，不是可链接进 Rust 核心的依赖。
- NSH 仅作 UI 嵌入端；nshm 是构建期模块，nshpkg 是 UI 扩展包，均非 core SDK。
- SDK 迁入：仅纯数据 / 纯函数且无新增重依赖的词表可入 `xylitol-plugin-sdk`（逐案审议）；传输 / SDK / 运行时 / 渲染器留在插件或独立适配器。

## 6. 已运行校验与证据（2026-12-20）

以下为提交前在 **macOS 主机**上的原始校验快照（Linux 主机须独立复跑，不得用本表代替实跑）：

| 检查 | 结果 |
|---|---|
| `llman-sdd validate --specs --strict` | 通过：60 个 spec，60 passed，0 failed |
| `llman-sdd studio validate --specs` | 通过：0 errors，2 warnings（既有） |
| `python3.11 scripts/check_graph_anchors.py --check --root . --mode strict` | exit 0 |
| `python3.11 scripts/check_crate_graph.py --check --verbose` | `ok: 24 target crates; forbidden edges clear` |
| `llman-sdd validate --specs --check --strict` | 通过：exit 0；60/60 spec；`anchors.ok=true`、`strict=true`、`scannedFiles=879`、`totalAnchors=64`、`issues=[]`；已执行 `cargo nextest run --all-features --test bdd --profile agent --show-progress none` |

复现命令（仓库根）：

```sh
llman-sdd validate --specs --strict
llman-sdd studio validate --specs
llman-sdd validate --specs --check --strict
python3.11 scripts/check_graph_anchors.py --check --root . --mode strict --verbose
python3.11 scripts/check_crate_graph.py --check --verbose
git diff --check
```

## 7. 跨主机恢复步骤

1. 切换到分支 `docs/core-boundary-map`（本文件与 spec 改动同分支）。若复制到别的主机，可运行 `git show HEAD:core-boundary-handoff.tmp.md` 或直接 checkout 该分支。
2. 读 [§0–§4](#0-一分钟摘要) 恢复设计与审计结论；读 [§5](#5-官方协议调研快照截至-2026-12-20) 掌握协议调研，无需重新检索网页。
3. 在本机选 Python ≥3.11 复跑 [§6](#6-已运行校验与证据2026-12-20) 中的校验命令（macOS 快照不能替代 Linux 实跑）。
4. 若继续调研，可浅克隆官方仓至 `../`（见 [§5.1](#51-本地浅克隆与版本基线)），以当地 HEAD 为准；OAR 需拉取 `≥0.155.4`，ACP 稳定目标仍按 v1 评估（v2 Preview 单独试验）。
5. 从 [§8](#8-待决与下一步) 选择下一步；所有未交付协议实现须先立 change / proposal / research，再改 live spec。

## 8. 待决与下一步

### 8.1 已落盘范围（可 review）

- **已实施范围**：`agent-core` 主图归位 + 独立 `architecture-core-boundary` + 索引与锚点（未做 TUI 条款拆分与过期规则批修）。
- **待确认**：是否继续推进 TUI 条款拆分批次或过期规格修复批次；若 review 认为边界图过重，可回退 `architecture-core-boundary` 的 decision table 或独立 capability。
- **review 重点**：图谱语义是否与源码一致、N6 出口覆盖是否合适、`architecture-system-map` 引用是否保持；提交前按 `llman-sdd-review` 独立复核。

### 8.2 后续候选（勿混入同一个大 change）

1. **TUI 条款拆分批次**：将 [§4.3](#43-tuiclient-耦合清单候选后续拆分未动) 的客户端呈现 / 输入条款移出 core specs，保留 host / protocol 通用契约；同步修 BDD 绑定与测试。
2. **过期规格修复批次**：[§4.2](#42-已核实但尚未修的旧规则) 第 1–5 条可先修；第 4 条涉及实现缺口须另立 fix / change；第 6 条先补官方行为核对。
3. **deferred proposal**：为 MCP Apps Host 适配器、ACP v1 适配器（v2 Preview 另立）、OAR runtime adapter、NSH UI 嵌入端与 host capability 映射分别立项，勿合并为“万能兼容层”。先为真实消费者补 research，尤其是 **MCP Apps stable vs MCP core 2026-07-28 的互操作**与 **ACP session 级 MCP servers**。
4. **核心 seam 升格**：仅当适配器真实需要且既有端口表达不了时，按 [§5.7](#57-多个协议共同指向的未来-seam均未交付) 逐项以 change 引入；不预埋 `XyAcp` / `XyOar` / `XyNsh`。
5. **架构索引旧偏差**：`architecture-system-map` 的信封 / 入口描述与 [§4.2](#42-已核实但尚未修的旧规则) 启动命名，在后续文档修复批次处理。

### 8.3 重要非目标

- 不把 MCP Apps draft / SDK 2.2 新词条、ACP v2 Preview、OAR 0.x 兼容承诺、NSH nshpkg 包格式 / 签名 / 扩展 API 写成现行 live spec。
- 不把 `XyDriver` / 会话存储 / 凭据暴露给 nshpkg JS。
- 不在核心为 ACP / OAR / MCP Apps 新增事件或方法分支；由适配器先翻译为领域语义。

## 9. 外部来源索引（官方优先）

- **NSH**
  - 文档入口：<https://nsh.dev/zh-CN/docs/>
  - nshm / nshpkg / 扩展：<https://nsh.dev/zh-CN/docs/nshm.md> · <https://nsh.dev/zh-CN/docs/nshpkg.md> · <https://nsh.dev/zh-CN/docs/extensions.md>
  - 架构 / 嵌入 / TUI / MCP：<https://nsh.dev/zh-CN/docs/architecture.md> · <https://nsh.dev/zh-CN/docs/embedding.md> · <https://nsh.dev/zh-CN/docs/tui.md> · <https://nsh.dev/zh-CN/docs/mcp.md>
  - 沙箱与 Host 接口：<https://nsh.dev/zh-CN/docs/sandbox-and-capabilities.md> · <https://nsh.dev/zh-CN/modules/nsh.md#host>
  - Release：<https://github.com/longbridge/nsh/releases/tag/v0.10.1>
- **MCP core（2026-07-28）**
  - 规范主页：<https://modelcontextprotocol.io/specification/2026-07-28>
  - Changelog / 架构 / 基础：<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/changelog.mdx> · <https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/architecture/index.mdx> · <https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/basic/index.mdx>
  - 扩展机制：<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/extensions/overview.mdx>
- **MCP Apps**
  - 规范（stable / draft）：<https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx> · <https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/draft/apps.mdx>
  - 概览 / Release：<https://github.com/modelcontextprotocol/ext-apps/blob/main/docs/overview.md> · <https://github.com/modelcontextprotocol/ext-apps/releases/tag/v2.2.0>
- **ACP**
  - 仓库与 README：<https://github.com/agentclientprotocol/agent-client-protocol> · <https://github.com/agentclientprotocol/agent-client-protocol/blob/main/README.md>
  - 传输规范（v1 / v2）：<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v1/transports.mdx> · <https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/transports.mdx>
  - v2 生命周期与工具调用：<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/prompt-lifecycle.mdx> · <https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/tool-calls.mdx>
  - Schema Changelog（v1 / v2）：<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/schema/v1/CHANGELOG.md> · <https://github.com/agentclientprotocol/agent-client-protocol/blob/main/schema/v2/CHANGELOG.md>
- **OAR**
  - 仓库 / Spec / 设计 / 兼容矩阵：<https://github.com/botiverse/oar> · <https://github.com/botiverse/oar/blob/main/docs/spec/README.md> · <https://github.com/botiverse/oar/blob/main/docs/design/system.md> · <https://github.com/botiverse/oar/blob/main/docs/spec/runtime-matrix.md>
  - Release：<https://github.com/botiverse/oar/releases/tag/v0.155.4>
  - 同名异义参考（IETF SCITT OAR）：<https://datatracker.ietf.org/doc/draft-malhotra-scitt-oar/01/>
- **本仓只读依据**
  - `src/AGENTS.md`、`scripts/check_crate_graph.py`
  - `crates/xylitol-plugin-sdk/src/lib.rs`、`crates/xylitol-plugin-sdk/src/lifecycle.rs`、`crates/xylitol-plugin-sdk/src/session/capability.rs`
  - `crates/xylitol-runtime/src/driver/proto.rs`
  - `crates/xylitol-serve/src/occupancy/envelope.rs`、`crates/xylitol-serve/src/occupancy/host.rs`
  - `plugins/xylitol-official-plugin-mcp/src/client.rs`

## 10. 术语

- **core**：客户端无关的会话 / 轮次 / 工具 / 权限 / 持久化 / 领域事件执行面（不含 UI 渲染）。
- **稳定 SDK（`xylitol-plugin-sdk`）**：共享词表、端口、注册表、生命周期契约、纯数据 / 纯函数与轻量观测埋点语义。`XyEvent` 定义在 `xylitol-plugin-sdk` 的生命周期契约中（runtime 再导出）；`XyDriver` 是 runtime 导出的应用契约，不在 `xylitol-plugin-sdk` 内。
- **适配器**：把外部协议 / 厂商 / 实现翻译为领域语义的插件或独立进程；不进入 core 的事件闭集与状态机。
- **变量面**：高频 UI / 客户端功能、外部协议、传输与实现；允许独立演进与替换。
- **deferred proposal**：未交付方向的延后立项；不得写成现行 live spec 的硬要求。
