# xylitol core 路径：不变面 / 可演进面 / 变量面 分级

| 项 | 内容 |
|---|---|
| 更新时间 | 2026-12-20 |
| 分支 | `docs/core-boundary-map` |
| 范围 | 只看核心后端和 SDK 维护面：`agent-*` `domain-*` `infra-*` `protocol-app` `server-core` `runtime-*` `layer-architecture` `architecture-*`。TUI 等客户端不在范围内 |
| 前置 | `core-boundary-handoff.tmp.md` §1 已定的二分法（不变量 / 变量） |

## 0. 为什么二分法不够

handoff 和 `architecture-core-boundary` 把核心分成「长期不变量」和「变量」两类。但核心里有一类东西**现在由 core 持有，将来可能会改**。最典型的是 loop 扩展模型：七阶段中间件、插件只能通过返回值参与、不引入 `ReActStrategy` trait。如果把它写成不变量，以后演进时就要推翻规格；如果写成变量，又会让适配器误以为可以绕开它。

所以分成三级：

| 级别 | 含义 | 改动门槛 | 谁可以依赖 |
|---|---|---|---|
| **T0 不变面** | 所有客户端、协议适配器、SDK 消费者共同依赖的语义契约 | 破坏性变更：要做版本协商并给迁移路径 | 任何人 |
| **T1 可演进策略面** | core 当前持有的设计决策，有意可调 | 单独立 change，并留决策记录；只能对外宣称「现行策略」 | core 内部、官方插件；**适配器不得依赖它的具体形状** |
| **T2 变量面** | 客户端、传输、协议、厂商、存储实现 | 局部改动，经端口或注册表接入 | 各自独立演进 |

> [!IMPORTANT]
> 判别标准：**如果换掉它，ACP / MCP Apps / OAR / nsh 适配器要不要跟着改？** 要改，就是 T0；只影响 core 内部行为或官方插件，就是 T1；只影响某一个端，就是 T2。

## 1. 分级清单（来自现有 specs 的规则）

### T0 不变面

| 不变量 | 规格出处 | 适配器为什么依赖它 |
|---|---|---|
| 会话是聚合根，轮次是提交边界（以 `AgentStart` / `AgentEnd` 为界） | agent-core r3382、agent-runtime「提交即轮次」 | ACP v2 / OAR 的 turn 映射 |
| 单写者：一会话一写者，忙碌时只能 steer / follow-up | agent-runtime「会话信箱单写者」、layer「一 session 一写者」 | 多客户端并发 |
| 命令回复晚于状态发布 | src/AGENTS.md 硬约束 | 任何 RPC 适配器读状态的一致性 |
| `AgentMessage` 是会话真源，模型消息只是投影 | agent-llm-projection、agent-session「单一上下文投影」 | resume / 导入 / OAR records |
| 权限终裁在 core；客户端和 metadata 都不授予权限 | domain-security、agent-tools | ACP `request_permission`、MCP Apps 发起的工具调用 |
| 取消语义：abort 会取消 provider 流并结束轮次，墙钟时间落盘 | agent-runtime abort 系列 | ACP `session/cancel` |
| 工具批的历史按源顺序写入；工具结果与工具调用 id 配对 | agent-runtime、agent-session-store | provider 校验、ACP tool upsert |
| 会话持久化只追加，会话树 / fork 语义固定 | agent-session-store「追加日志」「会话树」 | 恢复、分支 |
| 事件序列：同一个 seq 永远指向同一内容；journal 只存事实事件 | server-core「单调 seq」「重连 journal」 | 所有带 cursor 的协议（OAR seq 映射） |
| `XyEvent` 是领域事件语义（新增只能是增量，未知事件降级处理） | agent-runtime「xy-event-stream」「unknown-event-degrade」 | 所有出口 |

### T1 可演进策略面（现行，可调）

| 策略 | 规格出处 | 可能的演进方向 |
|---|---|---|
| **loop 扩展模型**：七阶段中间件、只通过返回值参与、不引入 Strategy trait、32 次续跑硬上限 | src/AGENTS.md loop 节、agent-runtime | 并行模型调用、workflow DAG 执行器、`handoff` 拓扑 |
| 工具表在下一轮次冻结生效；会话级能力覆盖在下一轮次生效 | agent-runtime「mutable-slots-next-turn」、agent-session「会话级能力覆盖」 | MCP 网关 / 延迟加载后，冻结对象从工具表变成网关 |
| MCP 工具强制串行（硬屏障） | agent-tools「dynamic-tool-mcp-hard-barrier」 | 按 server 声明的能力放宽 |
| 首轮工具门 / MCP 阻塞提交 | server-core「首轮工具门」、layer「MCP 随配置切换工具集」 | 排期 B1 要移除 |
| 压缩触发阈值、轮末溢出时压缩后重试 | domain-compaction、agent-runtime「轮末阈值压缩」 | 策略插件化 |
| 系统提示组装顺序、上下文注入位置、前缀 epoch 稳定 | agent-prompt、agent-session「前缀 epoch 稳定」 | McpContextDelta |
| 工具并发类与批屏障 | agent-tools「builtin-tool-concurrency-class」 | — |
| subagent 只读、隔离 runtime | agent-subagent | 可写 subagent（c3216） |
| `AgentCapabilities` 的职责清单 | src/AGENTS.md | 新能力先问「是否属于此列」 |

### T2 变量面

| 变量 | 现在的落点 |
|---|---|
| 产品线协议：JSON-RPC 四象限信封、WS 心跳、方法表 | `xylitol-protocol` / `xylitol-wire` / `xylitol-serve`。**它是众多入口适配器之一**，和未来的 ACP、nshm host API 地位平等 |
| 传输：HTTP / WS / stdio | serve，以及各协议插件 |
| provider 方言、鉴权、prompt caching 标记 | provider 插件 |
| MCP 传输、OAuth、MCP Apps UI 资源 | mcp 插件 / 未来的 Apps 适配器 |
| 会话存储的物理格式（JSONL、驼峰字段、fsync 策略） | session 插件（树语义属于 T0） |
| 导出格式（HTML / JSONL） | session 导出 |
| 客户端呈现、输入、键位、主题 | 端（将来可能是 nsh） |

## 2. 现有 specs 里分级错位的地方（建议补充或迁移）

| 规格 / 规则 | 问题 | 建议 |
|---|---|---|
| `architecture-core-boundary` r3427 | 只有二分法，loop 扩展这类 T1 没有归属 | 在 `@decision_table` 里加一列「换掉它适配器是否受影响」，或新增一条规则「不变面分级」（见 §3） |
| `server-core` | 把产品 wire 细节（WS 心跳、resync）和 T0 的 seq / journal 不变量写在同一份规格里 | 把 seq / journal 不变量抽成独立规则并标为协议无关；wire 细节留在原处 |
| `server-core` 首轮工具门、`layer-architecture` MCP 切换 | 现行策略被写成了必须 | 标成 T1 现行策略，为排期 B1 让路 |
| `agent-session-store` 导出 HTML / HTML 工具渲染 | 呈现逻辑混进了存储规格 | 迁到导出适配器规格 |
| `runtime-config` tui-editor-history-seed-sessions、`layer-architecture`「TUI 消费 session-tree」、`agent-tools` r1152 ask-tui-only-builtin | 客户端条款混进核心规格 | 归入 handoff §4.3 的 TUI 拆分批（排期 A2） |
| `protocol-app` | 「一份方法表」「单一产品真源」容易被理解成唯一入口 | 补一句：产品协议是入口适配器之一，ACP / nshm 等入口应翻译为同一组领域命令，不要求复用这个方法表 |
| `agent-runtime` 67 条规则 | T0 与 T1 混在一起，难以审查 | 用标签（如 `@tier:t0` / `@tier:t1`）标注；工具是否支持待确认 |

## 3. spec 补充（已落盘：architecture-core-boundary r3428）

给 `architecture-core-boundary` 新增一条规则：

```gherkin
  @req:rXXXX
  规则: 不变面分级
    核心规格条款必须可归入三级之一：不变面（所有入口适配器与 SDK 消费者共同依赖的语义，变更需版本协商与迁移路径）、
    可演进策略面（核心现行持有、可经独立 change 与决策记录调整，适配器不得依赖其具体形状）、
    变量面（客户端、传输、协议、厂商与存储实现，经端口或注册表接入）。
    判别依据为「替换该条款是否迫使入口适配器同步修改」。

    @decision_table
    场景大纲: 条款分级裁决

      例子:
        | 入口适配器须同步修改 | 仅影响核心或官方插件行为 | 级别 |
        | 是 | 否 | 不变面 |
        | 否 | 是 | 可演进策略面 |
        | 否 | 否 | 变量面 |
```

## 4. 对排期的影响

- 在 A1（过期规格修复）里加入「T1 标注」：把首轮工具门、loop 扩展等标成现行策略。
- 第 3 节这条新规则建议放在 A0 之后、A2 之前合入，这样 TUI 拆分时可以直接按分级裁决。
- 后续 ACP / OAR 适配器的 proposal 应只引用 T0，引用 T1 时必须说明需要它保持稳定。
