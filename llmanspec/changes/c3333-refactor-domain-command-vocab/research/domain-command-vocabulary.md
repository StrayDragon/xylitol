# 调研：领域命令词表从产品线协议剥离

| 项 | 内容 |
|---|---|
| 日期 | 2026-12-20 |
| 关联 change | `c3333-refactor-domain-command-vocab`（排期 A 线 A4） |
| 前置判定 | `architecture-core-boundary` r3428、`core-surface-tiers.tmp.md` 的 T2 变量面结论 |
| 状态 | 调研已审核，按推荐方案处理；实现未开始，本稿不改 Rust 代码与 live spec |

## 结论

建议把领域 `Command` 词表移入 `xylitol-plugin-sdk`。`xylitol-protocol` 只保留
方法表、wire DTO 与双向映射，依赖方向改为协议依赖 SDK，SDK 不再依赖协议。
领域命令只覆盖可由共享 dispatch 执行的会话命令；入口与传输级变体留在产品协议或
serve 的 payload 类型，不进入 SDK。`Exec` 执行类是产品协议 / 客户端策略，留在
`xylitol-protocol`，不随词表进入 SDK。

## 1. 现状

### 1.1 唯一的反向依赖

`xylitol-plugin-sdk` 对协议的依赖只来自一处：

- `crates/xylitol-plugin-sdk/src/dispatch.rs:9` 引入 `xylitol_protocol::Command`。
- `crates/xylitol-plugin-sdk/src/dispatch.rs:56-62` 的 `SessionCommandExecutor`
  以该 `Command` 为入参；`:116-128` 的 `variant_name` / `transport_variant_error`
  同样依赖它。
- `crates/xylitol-plugin-sdk/Cargo.toml:32` 声明 `xylitol-protocol`。

`src/AGENTS.md:100` 把这条边写成合法规则；`scripts/check_crate_graph.py:53-54`
也只允许 `sdk → protocol`，不允许反向边。r3428 已把产品线协议定为变量面中的入口
适配器之一，因此这条边把适配器的命令形状钉进了稳定 SDK，与分级结论相反。

对比领域事件，同一问题已经有成熟拆法：`XyEvent` 在 SDK（`lifecycle.rs`），
wire 形状是 `protocol::Event`，映射在 `xylitol-wire`（`wire/src/event.rs`）。
命令目前缺少这层拆分，`protocol::Command` 同时充当领域命令与 wire 载荷。

### 1.2 `Command` 当前承担的三种角色

| 角色 | 证据 | 问题 |
|---|---|---|
| wire serde DTO | `crates/xylitol-protocol/src/command.rs:6-8` 用 `#[serde(tag = "type", rename_all = "snake_case")]`，方法名直接等于变体名 | 领域类型带着产品协议序列化形状；remote 客户端用 `serde_json::to_value(&cmd)` 的 `type` 字段推导方法名（`app-tui/src/driver/remote.rs:1017-1026`） |
| 共享 dispatch 入参 | `sdk/src/dispatch.rs:56-62`；kernel 的 `SessionCommandExecutor` 实现在 `kernel/src/driver/command_exec.rs:16`；serve 的 `OccupancyEngine::execute_command`（`serve/src/occupancy/engine.rs:20`） | SDK 契约绑上了一个入口适配器 crate |
| 入口 / 传输方法词表 | `command.rs` 共 51 个变体，含 Prompt、Subscribe、AnswerQuestion、Quit、MCP 方法、workspace 方法 | kernel dispatch 把其中 12 个当「transport variant」拒绝（`kernel/src/driver/command_exec.rs:97-109`）；serve 对这些方法直接用自身 payload 与 driver 方法处理（`serve/src/occupancy/host.rs:2114`、`:2221`、`:2368-2470`） |

另外，协议自己的 wire 类型与 SDK 领域类型已经分叉：`protocol::SessionTreeKind`
（`protocol/src/session_tree.rs`）和 `sdk::session::SessionTreeKind`
（`plugin-sdk/src/session/tree.rs`）并存；kernel 的会话树执行固定传 SDK 类型
（`kernel/src/driver/command_exec.rs:292-304`）。`Command` 因搬移位置而必须携带
哪一侧的类型，是落地时要明确处理的一步。

### 1.3 消费面

| 位置 | 现状 | 目标 |
|---|---|---|
| `xylitol-plugin-sdk/src/dispatch.rs` | trait、辅助函数与导出都以协议 `Command` 为入参 | 以 SDK `Command` 为入参，删除对协议 crate 的依赖 |
| `xylitol-protocol/src/registry.rs` | `parse_command`（`:228`）用方法名 + payload 反序列化为 `Command`；`exec_class`（`:174`）逐变体匹配 | 保留方法表与 `Exec`；`parse_command` 返回 SDK `Command`；增加出站命令到 `(method, payload)` 的映射 |
| `xylitol-serve/src/occupancy/host.rs`、`engine.rs` | 导入协议 `Command`，解析后交给 `OccupancyEngine::execute_command`；少数分支按变体判断 | 使用 SDK `Command`；协议映射入口不变 |
| `xylitol-kernel/src/driver/command_exec.rs`、`dispatch.rs`、`occupancy/factory.rs` | 实现共享 dispatch 与 `OccupancyEngine`，把变体翻译成 driver 方法 | 匹配 SDK `Command`；不再导入协议 |
| `xylitol-app-tui/src/dispatch.rs`、`driver/remote.rs`、`effects/**` | 本地 dispatch、remote 序列化、slash 流程都构造协议 `Command`；remote 用 `type` 作方法名 | 构造 SDK `Command`；remote 经协议映射函数取方法名与 payload |
| `xylitol-app-tui/src/commands.rs` | 消费协议 `registry::Exec` 与 registry 守卫 | `Exec` 继续留协议；只改命令类型引用 |
| `xylitol-wire/src/event.rs` | 只做 `XyEvent ↔ protocol::Event` 映射，不碰 `Command` | 本次不改 |
| `tests/bdd/steps_protocol.rs:35`、`steps_app_tui_preview.rs:183` 等 | 直接反序列化协议 `Command`、枚举 `Command::VARIANTS` | 改用 SDK `Command` 或协议映射函数 |

## 2. 方案对比

### 2.1 词表落点

| 方案 | 可行性与代价 | 判断 |
|---|---|---|
| `xylitol-plugin-sdk` | 纯数据词表符合 sdk 收纳准则；`SessionCommandExecutor`、`DispatchOutcome`、`DispatchRejection`、`XyEvent`、`SessionTreeKind` 已在 sdk；runtime 依赖 sdk，app-tui 经 sdk 取词表且当前不依赖 runtime | 推荐 |
| `xylitol-runtime` | sdk 不能反向依赖 runtime；要保留 dispatch trait 就须把 `SessionCommandExecutor` / `DispatchOutcome` / `DispatchRejection` 一并迁走，或让客户端依赖 runtime 或再镜像一套 Command | 不推荐 |
| 留在 `xylitol-protocol` | 维持现状，r3428 的变量面判定无法在代码上成立；SDK 继续钉在入口适配器形状上 | 不可取 |

### 2.2 映射归属与依赖边

| 方案 | 改动 | 判断 |
|---|---|---|
| `xylitol-protocol` 做映射 | 协议增加 `protocol → sdk` 边，SDK 去掉 `sdk → protocol`；`serve` 继续经 `protocol::parse_command` 取得领域命令；TUI remote 经协议映射函数编码出站命令 | 推荐；方法表、wire DTO 与映射同处协议适配器 |
| `xylitol-wire` 做映射 | `wire` 已有 `protocol` 与 `sdk` 两条边；把命令映射与 `Event` 映射并列，协议保持无 xylitol 依赖；`parse_command` 需迁移或改签名 | 可选；为保持协议叶子要多改 serve / TUI / 测试入口 |
| serve 或各入口自行映射 | 每个入口维护方法名到领域命令的翻译 | 不推荐；会造第二套方法词表 |

推荐方案的依赖关系（只列相关边）：

```mermaid
flowchart LR
  PROTO["xylitol-protocol<br/>方法表 + wire DTO + 映射"]
  SDK["xylitol-plugin-sdk<br/>领域 Command / dispatch / 端口"]
  WIRE["xylitol-wire<br/>XyEvent ↔ Event"]
  RUNTIME["xylitol-runtime<br/>XyDriver"]
  SERVE["xylitol-serve"]
  KERNEL["xylitol-kernel"]
  TUI["xylitol-app-tui"]

  PROTO --> SDK
  WIRE --> PROTO
  WIRE --> SDK
  RUNTIME --> SDK
  SERVE --> PROTO
  SERVE --> SDK
  SERVE --> RUNTIME
  KERNEL --> SERVE
  KERNEL --> SDK
  TUI --> PROTO
  TUI --> SDK
```

`protocol → sdk` 是适配器依赖稳定词表的正常方向；SDK 回到无 xylitol 依赖的叶子。
需要同步 `scripts/check_crate_graph.py:53-54`、两个 crate 的 `Cargo.toml` 与
`src/AGENTS.md:100` 的收纳准则。不得保留 `protocol::Command` 兼容重导出，所有调用点
一次性改到新落点。

### 2.3 目标形状

**SDK（领域词表）**

- `xylitol-plugin-sdk` 新增命令模块，定义领域 `Command`；使用 SDK 自己的
  `SessionTreeKind` 等词表类型，不再依赖协议类型。
- 领域 `Command` 只保留共享 dispatch 实际执行的会话命令。kernel 现在拒绝的
  12 个 transport variant，以及由 serve 提前拦截的入口方法（如 `SessionDetach`），
  不进入领域词表；它们由协议 DTO 或 serve 的 payload 类型表达。
- 领域词表不带 wire serde tag，也不以方法名作为变体反序列化入口；协议负责
  `method + payload ↔ Command` 的映射。
- `SessionCommandExecutor`、`DispatchOutcome`、`DispatchRejection` 留在 SDK；
  `transport_variant_error` 在领域词表不再包含入口变体后可删除或退为未知变体处理。
- `variant_name` 可继续用 strum 生成，供日志与错误定位；它不再依赖协议 crate。

**协议（入口适配器）**

- 保留 `METHOD_*`、`REGISTRY`、`Auth`、`Exec` 等产品协议策略与方法表。
- 保留 wire DTO（例如 `WireCommand` 或逐方法 payload 类型）与现有 serde 校验，
  并在协议内提供：
  - 入站：`parse_command(method, payload) -> Result<sdk::Command, String>`，仅映射
    进入共享 dispatch 的方法；
  - 出站：领域 `Command` 到 `(method, payload)` 的映射，供 remote TUI 使用。
- serde 缺省值、未知字段容忍度、缺必填字段报错等现有协议行为必须保持不变；
  wire DTO 与领域词的映射用穷举 match 锁住，新增变体时编译期即暴露漏映射。
- `Exec` 与 `exec_class` 留在协议。领域词表缩到 dispatch 集合后，守卫测试改为
  校验「每个可 dispatch 的 wire 方法在 REGISTRY 有行，且行的 Exec 与命令执行类一致」，
  入口方法的 Exec 仍由 REGISTRY 行声明。
- 不把 `ProductSlashCommand`、`protocol::Event`、wire `TodoList` 等相邻对象迁入
  SDK；它们是另一批独立变更。

**调用点**

- serve：保留方法级特殊路径（prompt / subscribe / mcp / workspace / detach 等），
  这些路径继续用 wire payload；进入共享 dispatch 的路径用 SDK `Command`。
- kernel：`CommandExecutorView`、`dispatch`、`outcome_to_value` 与 `OccupancyEngine`
  实现改用 SDK `Command`。
- app-tui：本地 dispatch 与 slash 流程改用 SDK `Command`；remote 的
  `unary_cmd`、`bash_run`、`loaded_resources_snapshot`、`kick_generate_session_name`
  等序列化点改用协议的出站映射函数，不再从 `type` 字段猜方法名。
- tests：BDD 与协议单测改走新映射入口，并保留「词表 / 方法表逐项覆盖」守卫。

## 3. 规格与架构规则同步

该重构不改变产品可观察行为，但 spec 与 AGENTS 里有直接指向 `protocol::Command`
的代码组织描述，落地时需同步编辑。当前检索命中的位置：

| 文件 / 条款 | 现状要点 | 建议 |
|---|---|---|
| `llmanspec/specs/protocol-app/protocol-app.feature` r1693 | protocol 须定义 Command 枚举，command-backed 方法反序列化为此枚举 | 改为产品协议方法映射到稳定的领域命令词表；wire 行为（方法名寻址、载荷闭集）不变 |
| `protocol-app` r1691、r3028、r3079、:423 的订阅规则 | 直接引用 `protocol::Command` 或 `Command::Subscribe` 等 | 改为领域命令词表或 wire payload 表述；`Subscribe` 若退出领域词表，订阅规则落在 wire payload 上 |
| `server-core` r1776 | 经 `protocol::Command + dispatch` 执行 | 改为领域命令 + dispatch |
| `app-tui` r1165、`app-tui-commands` purpose / r1203 / r1197 | 斜杠语义复用 `protocol::Command`；Exec 守卫逐 `protocol::Command` 变体锁定 | 改为领域命令类型；Exec 的 SSOT 仍指 REGISTRY，并说明词表范围 |
| `app-tui-preview` r2909 | 不进 `protocol::Command` 公开面 | 改为不进领域命令公开面与跨进程命令方法 |
| `src/AGENTS.md:65`、`:85-86`、`:100` | 线协议以 Command/Event 为载荷；SDK 可经 sdk→protocol 引用 Command | 澄清 wire DTO 与领域命令的分工；删除 sdk→protocol 合法化；把命令映射归协议 |
| `scripts/check_crate_graph.py:53-54` | sdk 允许 protocol，protocol 无 xylitol 依赖 | 翻转为 sdk 无 xylitol 依赖、protocol 允许 sdk |

规格约束层级要求需求句不硬写内部类型名；以上改动以行为 / 数据契约表述为准，
不把 crate 路径写成产品必须。该重构本身是代码组织演进，按 `llmanspec/AGENTS.md`
可直接编辑 live `.feature` 并跑 `llman-sdd validate`。

## 4. 落地步骤（已审核，未实现）

1. 在 SDK 建立领域命令词表与 dispatch 契约，移除 SDK 对协议的依赖。
2. 在协议建立 wire DTO 与双向映射，翻转 crate 依赖边与 gate。
3. 迁移 serve、kernel、app-tui 与测试的调用点；删除兼容入口。
4. 同步 spec、`src/AGENTS.md` 与排期 A4 的说明。
5. 跑验证：协议映射守卫、现有 BDD、相关 crate 测试、crate graph 与 SDD 校验。

## 5. 验证计划

- `python3 scripts/check_crate_graph.py --check --verbose`：确认 sdk 无协议依赖、
  protocol 依赖 SDK 且无环。
- 协议单测：每个可 dispatch 的 wire 方法入站映射到预期领域命令；每个领域变体
  可出站回 wire 方法 + payload；缺必填字段报错、缺省字段与现有测试一致；
  REGISTRY / Exec 穷举守卫保持。
- 既有 BDD 与集成测试：`cargo nextest run --all-features --test bdd --profile agent --show-progress none`，
  以及受影响的 SDK / protocol / wire / serve / kernel / app-tui 包测试。
- `llman-sdd validate --strict`；落地为 change 时按 change 门禁再跑 `--check` 与
  `llman-sdd theorem check --deny-changes --run-verify`。
- 本阶段未执行上述 cargo / BDD 验证，因为未改 Rust 代码；仅校验了提案结构。

## 6. 风险与非目标

| 风险 / 边界 | 处理 |
|---|---|
| 拆 wire DTO 时改变 serde 行为（缺省值、未知字段、错误文案） | 沿用现有协议测试并新增逐方法映射测试；领域词表不参与 wire 反序列化 |
| 双词表漂移（wire DTO 与领域 Command） | 双向映射用穷举 match；协议测试逐方法覆盖；新增变体必须同时改映射 |
| transport variant 拆分影响 BDD / spec / TUI | 作为明确的审核项；若审核选择先保留变体集合，则只做落点迁移，拆分另立 change |
| SDK 依赖边翻转影响其他 crate | 翻转后受影响 crate 都允许依赖 SDK；`check_crate_graph.py` 是门禁 |
| 相邻词表扩散 | 本次不迁移 `ProductSlashCommand`、`protocol::Event`、wire Todo/SessionTree DTO；它们留在原处或另立变更 |

非目标：不改 JSON-RPC 方法名、请求 / 响应字段、事件闭集或客户端界面；不让领域
命令知道 wire 方法名；不新增 ACP / OAR 适配器预埋。

## 7. 已确认决策（2026-12-20 审核）

1. 领域词表落 `xylitol-plugin-sdk`。
2. 映射归属 `xylitol-protocol`，新增 `protocol → sdk` 边；SDK 不再依赖协议。
3. 同步拆出入口 / 传输级变体；领域词表只保留共享 dispatch 执行的会话命令。
4. `ProductSlashCommand`、wire Todo 与 SessionTree DTO 另立 change。

实现尚未开始；按审核要求先记录决策，不落地 Rust 代码与 live spec。
