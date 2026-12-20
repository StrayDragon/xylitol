# xylitol core / SDK 边界交接

> 更新时间：2026-12-20（Asia/Shanghai）
> 分支：`docs/core-boundary-map`
> 用途：跨 macOS / Linux 主机交接；对方只读本文件即可恢复目标、已核实结论、调研资料与下一步，不必重复做协议调研。
> 范围：**非客户端**。只看核心后端与 SDK 维护面；TUI/CLI 等用户客户端及其呈现细节不作为 core 不变量。
> 注意：仓库 `.gitignore` 忽略 `*.tmp.md`（`:13-15` 注释明确会话临时笔记不入库）。用户 2026-12-20 明确要求把这份交接文档直接放仓库根、后缀 `.tmp.md`，供 macOS/Linux 跨主机读取，因此本文件在 `docs/core-boundary-map` 分支上 force-add 跟踪；它是交接快照，不替代 live spec 或正式 change research。若后续把其中的长期调研提升为 change/deferred proposal，把耐久部分移入对应 `research/`。

## 0. 一分钟摘要

- **正确路线已确认**：把核心做成客户端无关、传输无关、协议实现无关的稳定执行面；界面/前端/主题/本地交互是高频变量，外部协议、模型方言、SDK 与传输栈是适配器变量。
- **本轮已落盘（live spec）**：
  1. 重写 `agent-core` 的单轮次主图，补上 `Host 请求接纳` 与单写者 `驱动会话Actor` 入口边界（跨进程产品路径先经 Host，同进程嵌入可直达 Driver Actor），替换错误的 TUI 出口为 `事件投影与出口`（Host，输出 `XyEvent` 领域流，不含渲染）。
  2. 新增独立 capability `architecture-core-boundary`，用 `@flow` / `@nodes` / `@decision_table` 表达“核心—SDK 端口—扩展适配器—外部能力”的分层与变化落点裁决。
  3. 更新 `ARCHITECTURE-INDEX.md` 顶部指向；在 `scripts/check_crate_graph.py` 增加纯注释图谱锚点。
- **未做**：没有迁移/删除既有 core specs 里的 TUI 专属条款；没有修完已发现的过期规格；没有创建 deferred proposal；没有实现任何 ACP / MCP Apps / OAR / NSH 适配器。
- **当前阶段**：本轮 spec/图改动已校验并经独立 review 返修；是否继续拆 TUI 条款、修过期规格、为未来适配器立 deferred proposal 仍待确认。全量校验证据见 §6。

## 1. 已确认原则与目标

用户目标：在当前 specs 中用 `[[graph tag]]` 梳理 core 后端/SDK 逻辑概览并合理补充；逐步放弃自建 TUI 库；未来可能由 NSH/TSX + nshm/nshpkg 提供客户端层；核心要保持稳定，并为最新 MCP（包括 MCP Apps）、ACP、OAR 兼容面、SDK 迁入做内聚准备。

已确认的“不变量 / 变量”分层：

| 面 | 归属 | 判断标准 |
|---|---|---|
| 长期不变量（低变动、高代价） | core / 稳定 SDK | 会话聚合、turn 提交边界、单写者、上下文投影、工具批、权限终裁、收束/压缩、持久化、领域事件语义 |
| 高频客户端变量 | client / UI 适配层 | 呈现、布局、主题、输入、键位、本地编辑、滚动、交互状态、前端框架（如未来 TSX/nsh） |
| 外部驱动变量 | 独立 adapter / plugin | 模型方言、工具/资源协议、外部 agent/client 协议、外部 SDK、传输栈、存储/观测实现 |
| 传输/接入变量 | host ingress 适配层 | 跨进程产品协议、同进程嵌入入口、编码/监听实现 |

硬边界：

- 核心主干和 SDK 不得依赖具体客户端、渲染器、传输栈或厂商/协议 SDK。
- 客户端只经产品应用协议或嵌入契约提交命令、消费领域事件，不得把 UI 状态写进核心状态机，也不得成为授权终裁者。
- 稳定 SDK（`xylitol-plugin-sdk`）只承载共享词表、端口、注册表、生命周期契约、纯数据/纯函数与轻量观测埋点语义；HTTP 栈、协议实现、厂商 SDK 不得进入 core / `xylitol-plugin-sdk`。
- 模型、工具、外部插件、存储/观测等外部实现必须由独立适配器经既有端口/注册表/服务/领域事件接入，把外部形状翻译为领域语义；核心不得为单一协议或厂商增加特判。
- 不把未交付方向写成现行 live spec 的硬要求，也不预埋 `XyAcp` / `XyOar` 空壳。

## 2. 本轮实际落盘的改动

### 2.1 `llmanspec/specs/agent-core/agent-core.feature`

- 保留 `@req:r3382` 与原场景名 `单轮次主流程` / `主干节点`（已有代码锚点在 `crates/xylitol-runtime/src/agent/runtime/react/mod.rs:499-500`，不破坏）。
- purpose 改为客户端无关的核心主干概览。
- 主图实体节点共 9 个（不超过 5–9 上限）：`Host 请求接纳`（仅跨进程产品路径）、`驱动会话Actor`、`会话聚合装配`、`轮次用例`、`模型消息层`、`工具执行服务`、`收尾策略`、`会话仓储`、`事件投影与出口`。
- 入口分两条且共用后续主干：跨进程产品调用 → `Host 请求接纳` → `驱动会话Actor`；同进程嵌入调用 → 直接 `驱动会话Actor`。`Host 请求接纳` 不适用于嵌入路径，也不要求嵌入占监听。
- 新增的边界节点：
  - `Host 请求接纳`：跨进程产品入口；信封解析后的会话槽、幂等准入、journal 与队列唤醒；不含客户端键位/渲染状态。
  - `驱动会话Actor`：所有轮次共用的单写者入口；单会话信箱按序受理、命令回复顺序由 Driver Actor 持有；不展开 ReAct 内部步骤。
- 出口从旧 `事件出口适配器`（执行方 `client`、`XyEvent→UI`、引用 `@req:r1180#忙碌相位推进`）改为 `事件投影与出口`（执行方 `host`）：`XyEvent` 领域流经 Host 投影到 journal/广播，或由进程内调用方消费；客户端渲染不在核心。移除了 `已渲染` 终态与 `r1180`（`app-tui-bridge`）引用。
- 保留原有内部锚点引用：`r3312#会话消息投影推进`、`r1151#工具批窗口推进`、`r1408#轮次收尾压缩分流推进`、`r3210#会话图边落盘推进`。未复制已降级的槽生命周期/MCP 租约图（见 `DEMOTED-GRAPHS.md`）。
- 退出分支保留 `[结束:成功]` / `[结束:失败]`，与父域 `architecture-system-map` r3421 对子图出口的覆盖检查相容。

### 2.2 新 capability：`architecture-core-boundary`（r3427）

文件：`llmanspec/specs/architecture-core-boundary/architecture-core-boundary.feature`。

规则 `核心与变量边界` 把上述原则写成现行架构契约；三张图：

1. `@flow` **核心适配边界推进**：
   - 两条入口：跨进程产品调用 → `协议适配`；同进程库调用 → `嵌入适配`。
   - 两者规范化后进入 `核心主干`。
   - 核心需要可替换能力时 → `SDK 端口` → `扩展适配` → `外部能力` → 返回领域结果。
   - 核心以成功/失败终结；成功出口 `[结束:领域事件]`，不包含 UI 渲染。子图出口名 `成功`/`失败` 已在 `核心主干` 节点分支覆盖（N6 校验要求）。
2. `@nodes` **核心边界节点**：`协议适配`、`嵌入适配`、`核心主干`（引用 `@req:r3382#单轮次主流程`）、`SDK 端口`、`扩展适配`、`外部能力`；每个节点填写执行方、人类说明与完成标准。
3. `@decision_table` **变化落点裁决**（两个独立输入条件：是否改变跨客户端可观察语义、是否绑定外部协议/传输/呈现）：

| 改变跨客户端语义 | 绑定外部协议或呈现 | 落点 |
|---|---|---|
| 是 | 否 | 核心与稳定 SDK，先补行为合约 |
| 是 | 是 | 核心先定语义，外部实现归独立适配器 |
| 否 | 否 | 既有配置、注册表或端口扩展 |
| 否 | 是 | 客户端或协议适配层，不进入核心状态机 |

### 2.3 其他文件

- `llmanspec/specs/ARCHITECTURE-INDEX.md` 顶部：说明 core 主流程以 `agent-core` 为准，SDK/适配边界以 `architecture-core-boundary` 为准；`architecture-system-map` 仍是 L0/L1 能力域索引；TUI/client 不进入 core 主图。
- `scripts/check_crate_graph.py`：在 docstring 后增加 3 行纯注释锚点（`r3427#核心适配边界推进`、`#核心边界节点`、`#变化落点裁决`），无行为改动，供 graph anchor strict gate 识别。锚点只是存在/匹配的软绑定；该脚本只守已列出的 `xylitol-*` crate 边，不证明三类法规语义或任意未列依赖。
- 本文件 `core-boundary-handoff.tmp.md`：根级交接文档；`.gitignore` 忽略 `*.tmp.md`，按用户跨机交接要求 `git add -f` 纳入分支跟踪；不替代正式 change research。
- `.tmp/core-boundary-ledger.md`（本机、忽略）：开发过程账本，含更细的临时状态；跨机以本文件为准。

### 2.4 本轮明确未做

- 没有把 TUI 专属条款从 core specs 迁移/删除（清单见 §4.3）。
- 没有修过期规则（清单见 §4.2）；其中多项属于独立 bug/行为变更，不适合和主图补充混修。
- 没有新建 `llmanspec/changes_deferred/<id>/` 或 active change；未来适配器方向只在本文件第 6/7 节调研与建议中。
- 没有改源码行为、没有新增 Rust/TS 依赖、没有实现 MCP Apps/ACP/OAR/NSH 适配器。

## 3. Core 主流程（review 用）

```text
[开始]
  → 请求接纳与会话槽（Host：信封已解析、会话槽、幂等准入、journal/队列唤醒）
  → 驱动会话Actor（按会话信箱串行；单写者；命令回复顺序由 Driver Actor 持有）
  → 会话聚合装配（会话 / prompt / store）
  → 轮次用例 ⇄ 模型消息层（AgentMessage → 模型消息投影）
                   ⇄ 工具执行服务（并发窗口 / 工具批）
  → 收尾策略（收束 / 压缩分流）
  → 会话仓储（会话树 / 落地）
  → 事件投影与出口（XyEvent 领域流 → Host wire/journal/广播，或进程内调用方消费）
  → 拒绝 → [结束:失败]；成功 → [结束:成功]
```

关键点：

- `XyDriver` 返回 `EventStream<XyEvent>`；Host 经 `xylitol-wire` 做事件映射，再写 journal/广播。客户端渲染不是 core 步骤。
- `XyEventSink` 是侧路生命周期（例如 compaction），不是多 client turn 总线；turn 事件走 `XyDriver::run` 的流。
- 工具批、上下文投影、收尾压缩、会话图落盘继续下钻既有子图，不在主图重复画。

## 4. 源码与规格证据（审计核实）

### 4.1 实际提交链（为什么主图要加两个前置节点）

- 产品信封先在 `crates/xylitol-serve/src/occupancy/envelope.rs:12-31` 解析，再 `dispatch_request`；`crates/xylitol-serve/src/occupancy/host.rs:2097-2188` 的 `HostState::handle_unary` 取 session 槽、做幂等准入后分发；写命令由 `dispatch_writer_unary`（`:2516-2617`）解析为 `Command` 交给 Driver。
- 组合根在 kernel：`crates/xylitol-kernel/src/builtins.rs:20-40` 注册官方插件；Host 启动后 `boot_ctx` → 端口/occupancy factory（`crates/xylitol-kernel/src/occupancy/runtime.rs:153-209`）；按会话物化 Driver（`crates/xylitol-kernel/src/occupancy/factory.rs:127-158`）。
- `crates/xylitol-runtime/src/driver/proto.rs:17-42` 定义 `XyDriver`；应用/领域事件是 `XyEvent`（`crates/xylitol-plugin-sdk/src/lifecycle.rs`，runtime 侧 `crates/xylitol-runtime/src/driver/types.rs:99`）。Host 用 `xylitol_wire::event_to_wire` 转产品事件并写 journal/广播（`crates/xylitol-serve/src/occupancy/host.rs:735-765`）。
- 旧 `agent-core` 的主图从“用户提交→会话聚合装配”开始，且把出口归给 `client`，并引用 `app-tui-bridge` 图 `r1180`；这是 TUI 耦合泄漏，不能作为多客户端/SDK 的主干。证据：`app-tui-bridge.feature:13,27`。
- 旧 architecture-system-map 的 `Host→信封非法→Protocol`（`architecture-system-map.feature:27-29`）与真实“serve 先解析信封再进 Host dispatch”的方向不符；本轮只记录为候选修，未改。

### 4.2 已核实但尚未修的旧规则

1. **AgentMessage 词表落点过期**：`llmanspec/specs/agent-llm-projection/agent-llm-projection.feature:8,15` 写“AgentMessage 物理模块位于 protocol 根、由 agent 提供并再导出”。实际 `AgentMessage::Llm/Env` 在 `crates/xylitol-plugin-sdk/src/message.rs`，投影在 `crates/xylitol-plugin-sdk/src/llm_project.rs`，runtime 只 `pub use`（`crates/xylitol-runtime/src/agent/llm_project.rs:1-3`）；protocol 的 `message.rs` 是 RPC 信封/负载。
2. **端口归属过期**：`agent-runtime.feature:51-61` 的 r1055/r1056 写 AgentBuilder 依赖 protocol 端口、protocol 提供 SessionStore/EventSink；实际 `crates/xylitol-runtime/src/agent/builder.rs:8-17` 直接依赖 SDK 端口，导出在 `crates/xylitol-plugin-sdk/src/lib.rs:124-136`；`XyEventSink` 只是侧路生命周期，不是多 client turn 总线（`src/AGENTS.md:94`）。
3. **MCP transport 描述冲突**：`infra-mcp.feature:15-16` 的 r1447 还写至少支持 Stdio 与 Sse/url；实际 `plugins/xylitol-official-plugin-mcp/src/config.rs:263-283` 仅 `stdio/http/custom`，`sse` 明确拒绝并提示使用 Streamable HTTP。`infra-mcp.feature` 的 r3239 已写对（stdio/http/custom）。
4. **MCP 多分片保真规则与实现不一致**：`infra-mcp.feature:93-105` 要求多分片不被拍平；实际 `McpToolAdapter` 把 `call_tool` 返回的整个 JSON 序列化成单段文本（`plugins/xylitol-official-plugin-mcp/src/client.rs:1838-1856`、`adapter.rs:77-95`），截断器只看单段 `[Text]`（`truncate.rs:58-68`），分片结构已丢。影响未来 MCP Apps/富内容，需另立 change；不要写成“已支持”。
5. **Host 启动入口描述过期**：`server-core.feature:14-20` r1794 写 `app::server` 经 `Kernel::boot(Host)`；实际 `crates/xylitol-kernel/src/occupancy/subcommand.rs:24-37` 走 `occupancy::runtime::start`（`:56-76`），内部 `boot_ctx` + `resolve_assembly` + `build_ports`（`:153-209`）。
6. **MCP `server/discover` 勘误（lead 复核）**：审计子代理曾称 r3271 probe 未实现，实际 `plugins/xylitol-official-plugin-mcp/src/client.rs:697-735` 的 `spawn_probes` 真调用 `peer.discover`，连接末尾 `:606` 启动；异步 probe 已交付。但实现只把结果存 `HashMap<String, CapabilityProbe>`，TTL 直接记 `discovered.ttl_ms`；未看到按 connection key 缓存、TTL 夹取 60s–1h、legacy 回退的完整实现。r3271 标为 **异步部分已实现；缓存键/夹取/回退待核对**，不能笼统说“未交付”。
7. **TUI 条款夹带**：`server-core` r2894（`server-core.feature:681-688`）把 Host `session_busy` 与 TUI Enter 键位映射写在一起；`agent-tools` r1152（`:606-612`）叫 `ask-tui-only-builtin`，实际 Host 物化任意 writer 时都装 ask gateway（`crates/xylitol-serve/src/occupancy/host.rs:1551-1575`）；`agent-tools` r3262 的通用 details 契约夹了 TUI 渲染场景。

### 4.3 TUI/client 耦合清单（候选后续拆分，未动）

- `agent-core`：旧出口 `r1180`、client 执行方、`已渲染`。**本轮已修**。
- `infra-mcp`：`r1452`（UI/启动非阻塞）、`r3275`（TUI prompt + ChoicePrompt + editor）、`r3276`（editor tray / @mcp 补全 / 快捷键）、`r3279`（TUI elicitation 表单槽）、`r3270`（TUI OAuth URL/同意/取消显示）等。
- `agent-todo`：`r1129`、`r3051`、`r3052`、`r1130` 等待办栏渲染/按键条款；核心的 todo 数据模型、latest-wins、出站投影和事件应保留。
- `agent-tools`：`r1152` 的 TUI-only 命名/注入结论；`r3262` 的 TUI 渲染验收步骤（Host 侧 `details/error_kind` 通用契约保留）。
- `runtime-config`：`r1736`、`r1739` 等 TUI 专属配置。
- `layer-architecture`：`r1513`、`r1516` 等旧 TUI 会话树/消费语义。
- 处理原则：把**客户端呈现/输入/键位/局部 UI 流程**留在或迁到 client specs；core 只保留协议/状态/host-side 契约。拆分会牵动 BDD 绑定与测试，需独立 change/批次。

## 5. 官方协议调研快照（截至 2026-12-20）

本地浅克隆（研究在 `../`，不是仓库依赖）：

| 对象 | 本地路径 / 远端 | 本地 HEAD | 备注 |
|---|---|---|---|
| ACP | `../agent-client-protocol` · <https://github.com/agentclientprotocol/agent-client-protocol> | `0514d64fa228df0b9def0446829d49046fc2e0f4`（2026-12-16） | README/规范/代码 |
| MCP Apps | `../mcp-ext-apps` · <https://github.com/modelcontextprotocol/ext-apps> | `28501ce9f6db6f3adf170915ebdbb2dac6915da3`（2026-12-20） | stable 与 draft 都在仓内 |
| MCP core | `../mcp-specification` · <https://github.com/modelcontextprotocol/modelcontextprotocol> | `4f01812225e7f3862d9ebf19de6b8e173e253102`（2026-12-18） | schema/docs/seps |
| OAR | `../oar` · <https://github.com/botiverse/oar> | `19ccd9a`（v0.131.0，2026-11-25） | **旧浅克隆**；最新为 npm/GitHub 0.155.4（2026-12-17），需再拉取 |

版本快照（子代理官方仓/网页核对）：

| 对象 | 截至 2026-12-20 可确认状态 |
|---|---|
| NSH | 文档站 v0.10.1；GitHub Release 2026-12-18 |
| MCP core | 修订 **2026-07-28**；前一版 2025-11-25 |
| MCP Apps | stable 规范 **2026-01-26**；另有 draft；SDK v2.2.0 于 2026-12-16 发布 |
| ACP | 稳定 wire 协议 **1**；schema artifact 1.39.0 与 v2 Preview 2.0.0-beta.8（2026-12-16） |
| botiverse/oar | **0.155.4**（2026-12-17）；0.x 迭代快；TS/ESM-only、Node 24+ |

### 5.1 NSH / nshm / nshpkg（不是 agent client/server 协议）

来源：<https://nsh.dev/zh-CN/docs/>、<https://nsh.dev/zh-CN/docs/nshm.md>、<https://nsh.dev/zh-CN/docs/nshpkg.md>、<https://nsh.dev/zh-CN/docs/sandbox-and-capabilities.md>、<https://nsh.dev/zh-CN/modules/nsh.md#host>。

- NSH 是可嵌入的 Native UI 运行时/框架；应用用 TSX，Rust 关键能力通过 **nshm**（发布到 crates.io/Git 的 crate 或带版本标签的 TSX 模块；`nsh add` 安装，`nsh.lock` 锁定；编译进宿主或打入 bundle）提供。
- **nshpkg** 是 `nsh publish` 生成的单个 JS/TSX 模块文件，可替换应用已有模块或向安装的应用添加页面/工具/菜单。**不包含 Rust、不能更新 Rust/运行时**；可带签名，但签名不赋予任意权限；受应用声明的 `capabilities` 限制。扩展包也是 nshpkg，与应用同引擎/VM、同等权限；需要隔离时用嵌入的小应用。
- 官方文档没有发现 nshm/nshpkg 的 client/server RPC 或会话协议。明确的 host 边界是 **`nsh.host`**：`host.call(name,args)` / `host.post` / `host.on`（Rust 有对应 host_call/host_post/on_host_event），JSON 参数，宿主实现函数，也受 `capabilities.host` 与宿主授权约束。
- NSH 自己的 MCP 服务器用 MCP Apps 展示交互预览；这是 NSH 的产品功能，不代表 nshm/nshpkg 是 agent 协议。NSH 甚至能以 ratatui 为 TUI 后端。

**对 xylitol 的判断**：NSH/TSX 是客户端/UI 变量面；nshm/nshpkg 不能进入 `xylitol-plugin-sdk` 或 agent 插件系统。若 xylitol 托管 NSH，应只经窄 host API 暴露受控命令与事件，逐项 allow capabilities；不把 `XyDriver`、会话存储、凭据或整个环境交给 nshpkg JS。UI 沙箱不能替代 host/core 的 session、trust、permission 终裁。

### 5.2 MCP core（2026-07-28 无状态化）

来源：<https://modelcontextprotocol.io/specification/2026-07-28>、<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/changelog.mdx>、`architecture/index.mdx`、`basic/index.mdx`、`docs/extensions/overview.mdx`。

- 删除协议级 session 与 `Mcp-Session-Id`；list 端点不再按连接变化；跨调用状态由 server 签发并通过普通工具参数传递的 handle 表达。
- 删除 `initialize` / `notifications/initialized` 握手；每个请求在 `_meta` 携带 `io.modelcontextprotocol/protocolVersion` 与 `clientCapabilities`；server 必须提供 `server/discover`。
- `subscriptions/listen` 取代旧 HTTP GET 与 resource subscribe/unsubscribe；变更通知带 `subscriptionId`。
- server 不再直接向 client 发 roots/sampling/elicitation 请求，改为 `InputRequiredResult` + client 重试的 MRTR 多轮请求；所有结果带 `resultType`。tasks 移出 core 成官方扩展 `io.modelcontextprotocol/tasks`；roots/sampling 标记 deprecated。
- 角色仍为 Host → 多个 Client、一个 Client 对应一个 Server；Host 负责权限、生命周期、用户同意与上下文聚合。扩展标识 `{vendor}/{extension}`，阶段 Experimental → Beta → Stable；client 每请求声明扩展支持，server 在 discover 声明。
- 本仓 MCP 插件：根 `Cargo.toml:111` 声明 `rmcp = "3.5.1"`，`Cargo.lock:4953-4954` 实际解析 **3.8.0**；启用 stdio 与 Streamable HTTP；`plugins/xylitol-official-plugin-mcp/src/client.rs:709` 调 `peer.discover`，`plugins/xylitol-official-plugin-mcp/src/subscription.rs` 用 `subscriptions/listen`；工具/资源/prompt 都适配到 `XyTool`。**没有 MCP Apps 的 UI 资源渲染、`ui/*` 桥或扩展能力表；未运行协议一致性测试，不能宣称完整符合 2026-07-28。**
- 需注意：MCP Apps stable 2026-01-26 的规范示例仍以 `initialize` 描述扩展协商；与本仓目标的新 core 2026-07-28（无 initialize）如何组合，官方资料尚未给出一致证据。配 SDK/schema 互操作测试后再定论，**不得在 live spec 里写成现行必须**。

### 5.3 MCP Apps（UI 宿主扩展）

来源：<https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx>、`docs/overview.md`、`specification/draft/apps.mdx`、v2.2.0 release。

- 扩展 ID `io.modelcontextprotocol/ui`；stable 2026-01-26；可选扩展，必须显式协商。它不是 TUI/NSH 的渲染协议。
- 资产：
  - 普通 MCP tool；tool `_meta.ui.resourceUri` 指向 UI resource。
  - 预声明 `ui://` resource，MIME 限 `text/html;profile=mcp-app`；resource `_meta.ui` 带 CSP 与 permissions 声明。
  - Host 侧 AppBridge 与 View 侧 App 是两个独立 JSON-RPC 连接；View 不直接连 MCP Server。不支持扩展的 Host 仍返回普通工具文本；UI 是渐进增强。
- 消息流：发现 tool/resource → Host `resources/read` 取 UI 资源 → 在沙箱 iframe 渲染 → View→Host `ui/initialize` / Host 返回上下文和能力 / View→Host `ui/notifications/initialized` → Host 推送工具输入/结果（可流式）→ View 可请求 tool call/resource read、`ui/message`、更新 model context、请求打开链接、调整 display mode/尺寸等 → Host 代理、审计、按策略处理 → teardown。Host→Server 走正常 MCP；Host↔View 是 JSON-RPC 2.0 over `postMessage`，两条通道不能合并。
- 安全：View 在受限 sandbox iframe；不能访问 Host DOM/cookie/storage；所有跨边界通信经可审计 postMessage；Host 阻断未在 `_meta.ui.csp` 声明的域，`connectDomains`/`resourceDomains`/`frameDomains`/`baseUriDomains` 映射 CSP；camera/mic/geolocation/clipboard 只是请求，Host 可拒绝；Host 控制文档，第三方 server 不直接提供 iframe 文档；控制 CPU/内存并提示沙箱边界，UI 仍可能社会工程。
- Draft 新增（**非 stable，不可写活规格**）：WebMCP 互操作、View state（`ui/set-view-state`）、tool `_meta.ui.entrypoints`、resource display modes；v2.2.0 称旧 `appCapabilities` 声明弃用。
- **对 xylitol**：MCP Apps 的 HTML/iframe/CSP/postMessage 属于 Host/client UI 适配面（例如未来 MCP Apps-capable host），不能塞进核心 ReAct 状态机或 `XyEvent` 闭集。核心保留工具/权限/并发/会话写入权；未来可由适配器输出客户端中立的 UI 资源引用/宿主能力描述，View 发起的工具调用与 message 必须重新走核心工具/权限/输入语义；TUI 等无 iframe 的客户端宣告不支持并回退普通文本。

### 5.4 ACP（Agent Client Protocol）

来源：<https://github.com/agentclientprotocol/agent-client-protocol>、README、`docs/protocol/v1/*`、`docs/protocol/v2/*`、`schema/v1/meta.json` 等。

- **稳定 wire 协议为 1**；wire 兼容由 `initialize.protocolVersion` 协商，并在能力协商中确定可选功能。Rust 分高层运行时 `agent-client-protocol` 与低层类型 `agent-client-protocol-schema`；crate/schema artifact 版本不等同 wire 版本。
- 截至 2026-12-16：schema artifacts 1.39.0 与 v2 Preview 2.0.0-beta.8；`agent-client-protocol-schema/src/version.rs` 的 `ProtocolVersion::LATEST = V1`；v2 需 `unstable_protocol_v2` feature，文档明确 Preview、未冻结，建议客户端 opt-in 并保留 v1。
- 传输：v1/v2 目前规范定义的唯一传输是 **JSON-RPC 2.0 over stdio，按换行分帧**；v2 禁止 batch，消息须 UTF-8、有序。远程 Streamable HTTP/WS 仍只是 transport RFD，自定义传输必须保留消息格式与生命周期。
- 生命周期：
  - `initialize` 协商版本/能力 → 认证 → `session/new` 或恢复（v1 `session/load`/`resume`；v2 `session/resume`）→ `session/prompt` → `session/update` 流式状态/tool 更新/权限请求 → `session/cancel`。
  - v1 的 prompt response 结束一个 turn；v2 的 prompt response 只确认消息已插入（返回 messageId），完成由 `state_update` 的 idle/stopReason 表示，background activity 可继续。
  - v2 移除 v1 的 client fs/terminal/session mode API，改由 Agent-owned terminal（仅展示）和 Client 提供的 MCP servers 承担；v1 的 `fs/read_text_file`、`fs/write_text_file`、`terminal/*`、`session/request_permission` 是可选 Client 能力，使用前必须检查 capabilities。
- 工具/权限维护面：`session/update` 的 tool call upsert 以 `toolCallId` 为键，带 name/kind/status/content/locations/rawInput/rawOutput；权限是 Agent→Client 的 `session/request_permission`；ACP 的 tool metadata（name/kind 等）是展示信息，**不授权限**。Agent 可创建 child subagent session，Client 不创建。
- 本仓现状：没有 ACP 实现/现行规则；`changes_deferred/c2943-add-resourcelink-agent` 的研究提到 ACP/ResourceLink。适配器需要自己拥有 stdio 进程/版本分支/sessionId 映射/权限选项编码/Client fs-terminal 代理（仅 v1）/client-provided MCP servers/子会话/取消。
- **对 xylitol**：
  - 若 xylitol 充当 ACP Agent：适配器把 ACP 生命周期/能力/权限翻译到 `XyDriver`/`XyEvent`/会话与权限语义；现有全局配置式 MCP 管理不足以直接表达 ACP session 传入的 MCP servers/cwd，需会话级外部资源绑定。不要把 ACP 方法塞进产品 `xylitol-protocol` 的 Command/REGISTRY，也不要把 `session/prompt` 的 RPC 完成等同于核心 `AgentEnd`。
  - 若 xylitol 作为 ACP Client 驱动外部 agent：单独 adapter/runtime，不把外部会话硬塞进当前单活动会话的 `XyDriver`。
  - v1 是当前可维护目标；v2 只做独立试验与 feature/版本门控，不写现行必须。
  - 官方 Rust SDK 只留 adapter/composition root，不进核心词表。

### 5.5 OAR（botiverse/oar，Open Agent Runtime）

来源：<https://github.com/botiverse/oar>、<https://github.com/botiverse/oar/blob/main/docs/spec/README.md>、`docs/design/system.md`、`packages/oar/src/contracts/session.ts`、`records.ts`、`runtime.ts`、runtime matrix。

- 定位：provider-independent programming interface for coding-agent runtimes（TS/pnpm 生态，`@botiverse/oar`）；目标统一驱动 Claude Code、Codex、Cursor、Pi、DSH 等 harness。**不是 wire 协议**；TS/ESM-only、Node 24+；Apache-2.0。
- 版本：最新 **0.155.4**（2026-12-17），0.x 发布节奏快；spec 自述 SHIPPED，但兼容承诺需实际适配器证据与 pin 版本。
- 契约：
  - `Runtime` 声明能力、安装/认证/模型与会话入口；`Session` 是有序、可恢复、自归因的 record stream。
  - raw records 分 frame/request/response，带单调 `seq`、session graph、`agentPath`；`Session.events()` 是扁平投影，`rawEvents()/records()` 保留原始帧。Host 负责 policy/storage/scheduling/presentation。
  - 兼容按能力声明：可选成员、typed acceptance/rejection、`UnsupportedOptionError`、refused session options；未观察到不得推断成功；部分子 agent 关系仍 opaque/未验证。
  - resume 打开新 stream（seq 0），但保留 runtime-native 会话身份；原 stream 不复用旧 seq。
  - OAR 内部对多个 runtime 复用 ACP；OAR ≠ ACP。它已有 DeepSeek Harness adapter，不是 xylitol。
- 同名异义：IETF `draft-malhotra-scitt-oar-01` 是 **Open Action Record**（审计证据/SCITT），与 botiverse/oar 不同；若需求指 IETF 版需另做调研。
- **对 xylitol**：应做独立 **OAR compatibility adapter**（TS/Node 包或桥接进程），经 xylitol host 协议/会话 API 暴露 `Runtime`/`Session`；不得把 OAR TS 类型塞进 Rust core 或 plugin-sdk。当前 host 的 `seq`/journal 与 OAR `seq`/cursor 不等同，适配器必须定义映射，不能直接混用。需显式能力声明、控制接受/拒绝、typed unsupported 与一致的单一写者/取消语义。

### 5.6 由多个协议共同指向的“未来 seam”（均未交付）

以下只作 deferred proposal/research 候选；**只有出现真实第二个消费者时**才以 change 升格，当前不得预埋空壳：

1. **语义能力声明/协商快照**：记录语义、范围（host/session/tool）、来源、支持/不支持/未知、拒绝原因、失效时机。当前 `CapabilityKind` 只服务会话工具/MCP server 启停（`crates/xylitol-plugin-sdk/src/session/capability.rs`），不等同协议能力协商。
2. **统一待决策/审批交互**：请求方、session/turn/tool-call 关联、可读描述、可选项、最终决定、取消/超时、审计；记住选择的策略由核心拥有。现有 `AskUserGateway` 是自由问答，不等同 MCP elicitation / ACP request_permission / OAR approvals。
3. **规范化工具调用事实模型**：toolCallId、来源/服务器/会话绑定、输入/进度/内容或 diff/终端引用/终态/错误/取消。当前 `XyEvent::ToolExecution*` 主要字符串，不能直接表达 ACP v2 upsert 或 OAR tool 生命周期；映射/wire 细节归适配器。
4. **会话级输入与后台工作语义**：区分“prompt 已接收”与“turn 已结束”，输入身份、队列/撤回/steer/cancel、foreground/background、可恢复 record/cursor。当前 `AgentStart/AgentEnd` 是 turn 提交边界，不能直接表达 ACP v2/OAR 的会话级语义。
5. **每会话外部资源绑定**：ACP client 提供的 MCP servers、workspace roots、凭据、工具/fs/terminal 代理的作用域与清理。当前 MCP 是进程配置驱动；传输与生命周期仍归 MCP/ACP 插件。

其他放置原则：

- MCP 适配器继续在官方 MCP 插件内使用 `rmcp`；MCP Apps Host UI 适配器单独做，需要 iframe/postMessage 的端才实现；若未来 xylitol 充当 MCP Server，另立 server adapter。
- OAR adapter 是 TS/Node 桥接层或独立进程；不是可链接进 Rust 核心的依赖。
- NSH 仅 UI 嵌入端；nshm 是构建期模块，nshpkg 是 UI 扩展包；都不是 core SDK。
- SDK 迁入：纯数据/纯函数且无新增重依赖的词表才可入 `xylitol-plugin-sdk`，逐案审议；传输/SDK/运行时/渲染器留插件或独立适配器。

## 6. 已运行校验与证据（2026-12-20）

| 检查 | 结果 |
|---|---|
| `llman-sdd validate --specs --strict` | 通过：60 个 spec，60 passed，0 failed |
| `llman-sdd studio validate --specs` | 通过：0 errors，2 warnings（既有） |
| `python3.11 scripts/check_graph_anchors.py --check --root . --mode strict` | exit 0 |
| `python3.11 scripts/check_crate_graph.py --check --verbose` | `ok: 24 target crates; forbidden edges clear` |
| `llman-sdd validate --specs --check --strict` | 通过：exit 0；60/60 spec；`anchors.ok=true`、`strict=true`、`scannedFiles=879`、`totalAnchors=64`、`issues=[]`；已执行配置的 `cargo nextest run --all-features --test bdd --profile agent --show-progress none` |
| `git diff --check` | 提交前执行，见下方 |

复现命令（在仓库根）：

```sh
llman-sdd validate --specs --strict
llman-sdd studio validate --specs
llman-sdd validate --specs --check --strict
python3.11 scripts/check_graph_anchors.py --check --root . --mode strict --verbose
python3.11 scripts/check_crate_graph.py --check --verbose
git diff --check
```

## 7. 跨主机恢复步骤

1. 切到/拉出分支 `docs/core-boundary-map`（本文件与 spec 改动同分支）。本文件因 ignore 规则需要确认已在 Git index/commit 中；若复制到别的主机，用 `git show HEAD:core-boundary-handoff.tmp.md` 或直接从分支 checkout。
2. 先读本文件 §0–§4 恢复设计/审计；READ §5 即可掌握协议研究，不需重新搜网页。
3. 在本机选一套 Python ≥3.11 执行校验命令；本文档记录的结果来自 macOS 主机。Linux 主机需独立复跑，不能用本文档结果代替实跑。
4. 若继续调研，可浅克隆官方仓到 `../`（见 §5 表），以当地 HEAD 为准；不要照抄本文档的本地 HEAD 当作永远最新。OAR 需拉取 ≥0.155.4；ACP stable 仍按 v1 评估，v2 Preview 独立试验。
5. 下一步工作从 §8 选择；所有未交付协议实现必须先 change/proposal/research，再改 live spec。

## 8. 待决与下一步

### 8.1 已落盘范围（可 review）

- 实际实施 = “A 的子集”：`agent-core` 主图归位 + 独立 `architecture-core-boundary` + 索引/锚点。
- 尚未得到用户对 **C（拆 TUI 条款）** 或任何过期规则批修的直接确认；若 review 认为边界图过重，可回退 `architecture-core-boundary` 的 decision table 或独立 capability。
- 需独立 review：图谱语义是否与源码一致、N6 出口覆盖是否合适、`architecture-system-map` 引用是否保持；提交前按项目 `llman-sdd-review` 流程独立复核。

### 8.2 后续候选（不要在一个大 change 里混做）

1. **TUI 条款拆分批次**：把 §4.3 的客户端呈现/输入条款移出 core specs，保留 host/protocol 通用契约；同步修 BDD 绑定与测试。
2. **过期规格修复批次**：§4.2 第 1–5 条可先修；第 4 条涉及实现缺口，另立 fix/change；第 6 条先补官方行为核对。
3. **deferred proposal**：为 MCP Apps Host 适配器、ACP v1 适配器（v2 Preview 另立）、OAR runtime adapter、NSH UI 嵌入端与 host capability 映射分别立项；不要合并成“万能兼容层”。先为真实消费者补 research，特别是 MCP Apps stable vs MCP core 2026-07-28 的互操作与 MCP session 级 MCP servers。
4. **核心 seam 升格**：只有当适配器实际需要且已有端口表达不了时，才按 §5.6 逐项以 change 引入；不先造 `XyAcp`/`XyOar`/`XyNsh`。
5. **架构索引旧偏差**：`architecture-system-map` 的 envelope/入口描述与 §4.2 的启动命名，可在后续文档修复批次处理。

### 8.3 重要非目标

- 不把 MCP Apps draft/SDK 2.2 新词条、ACP v2 Preview、OAR 0.x 兼容承诺、NSH nshpkg 包格式/签名/扩展 API 写成现行 live spec。
- 不把 `XyDriver`/会话存储/凭据暴露给 nshpkg JS。
- 不在核心为 ACP/OAR/MCP Apps 新增事件/方法分支；适配器先翻译到领域语义。

## 9. 外部来源索引（官方优先）

- NSH：<https://nsh.dev/zh-CN/docs/>、<https://nsh.dev/zh-CN/docs/nshm.md>、<https://nsh.dev/zh-CN/docs/nshpkg.md>、<https://nsh.dev/zh-CN/docs/extensions.md>、<https://nsh.dev/zh-CN/docs/architecture.md>、<https://nsh.dev/zh-CN/docs/embedding.md>、<https://nsh.dev/zh-CN/docs/tui.md>、<https://nsh.dev/zh-CN/docs/sandbox-and-capabilities.md>、<https://nsh.dev/zh-CN/modules/nsh.md#host>、<https://nsh.dev/zh-CN/docs/mcp.md>、<https://github.com/longbridge/nsh/releases/tag/v0.10.1>
- MCP：<https://modelcontextprotocol.io/specification/2026-07-28>、<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/changelog.mdx>、<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/architecture/index.mdx>、<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/basic/index.mdx>、<https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/extensions/overview.mdx>
- MCP Apps：<https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/2026-01-26/apps.mdx>、<https://github.com/modelcontextprotocol/ext-apps/blob/main/specification/draft/apps.mdx>、<https://github.com/modelcontextprotocol/ext-apps/blob/main/docs/overview.md>、<https://github.com/modelcontextprotocol/ext-apps/releases/tag/v2.2.0>
- ACP：<https://github.com/agentclientprotocol/agent-client-protocol>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/README.md>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v1/transports.mdx>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/transports.mdx>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/prompt-lifecycle.mdx>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/docs/protocol/v2/tool-calls.mdx>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/schema/v1/CHANGELOG.md>、<https://github.com/agentclientprotocol/agent-client-protocol/blob/main/schema/v2/CHANGELOG.md>
- OAR：<https://github.com/botiverse/oar>、<https://github.com/botiverse/oar/blob/main/docs/spec/README.md>、<https://github.com/botiverse/oar/blob/main/docs/design/system.md>、<https://github.com/botiverse/oar/blob/main/docs/spec/runtime-matrix.md>、<https://github.com/botiverse/oar/releases/tag/v0.155.4>、<https://datatracker.ietf.org/doc/draft-malhotra-scitt-oar/01/>
- 本仓只读依据：`src/AGENTS.md`、`scripts/check_crate_graph.py`、`crates/xylitol-plugin-sdk/src/lib.rs`、`crates/xylitol-runtime/src/driver/proto.rs`、`crates/xylitol-serve/src/occupancy/envelope.rs`、`crates/xylitol-serve/src/occupancy/host.rs`、`plugins/xylitol-official-plugin-mcp/src/client.rs`、`crates/xylitol-plugin-sdk/src/session/capability.rs`、`crates/xylitol-plugin-sdk/src/lifecycle.rs`

## 10. 术语

- **core**：客户端无关的会话/轮次/工具/权限/持久化/领域事件执行面（不含 UI 渲染）。
- **稳定 SDK（`xylitol-plugin-sdk`）**：共享词表、端口、注册表、生命周期契约、纯数据/纯函数与轻量观测埋点语义；`XyDriver` / `XyEvent` 是 runtime 导出的应用契约与领域流，不在 `xylitol-plugin-sdk` 内。
- **适配器**：把外部协议/厂商/实现翻译为领域语义的插件或独立进程；不进入 core 的事件闭集与状态机。
- **变量面**：高频 UI/客户端功能、外部协议、传输与实现；允许独立演进与替换。
- **deferred proposal**：未交付方向的延后立项；不得写成现行 live spec 的硬要求。
