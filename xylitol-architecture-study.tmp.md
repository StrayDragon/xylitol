# xylitol 架构学习指南（含 2026 主流 coding agent 对照）

> [!NOTE]
> xylitol 部分的依据：`src/AGENTS.md`（代码架构的单一真值源）、根 `AGENTS.md`、`agent-core` / `architecture-core-boundary` 规格，以及 `core-boundary-handoff.tmp.md`。竞品部分有两个来源：仓库里已逐个核实到 commit 的 `xylitol-mcp-enhancements-doc.tmp.md`；以及本次网络检索，后者多为二手综述，细节要以官方仓库为准。

## 1. 一句话心智模型

**模型像 CPU，上下文像 RAM，harness 像操作系统。** xylitol 是一个 Rust 写的 harness，用 host / client 分离。核心只管会话、轮次、工具、权限和持久化这几条不变量。界面、协议、厂商都算变量，一律放到适配器里。

## 2. 分层与 crate 地图

```mermaid
flowchart TD
    subgraph Client["客户端（变量）"]
        TUI["xylitol-app-tui + xylitol-tui（pi-tui fork）"]
        PRINT["xylitol-app-print"]
        EMB["库嵌入 xylitol::embed"]
    end
    subgraph Wire["线协议层"]
        PROTO["xylitol-protocol：JSON-RPC 2.0 四象限信封"]
        WIRE["xylitol-wire：XyEvent ↔ wire 映射"]
    end
    subgraph Host["Host"]
        SERVE["xylitol-serve：会话槽 / 幂等准入 / journal / 广播"]
        KERNEL["xylitol-kernel：组合根、插件注册、Driver 物化"]
    end
    subgraph Core["核心（不变量）"]
        RT["xylitol-runtime：XyDriver、Driver Actor、ReAct 七阶段"]
        SDK["xylitol-plugin-sdk：词表 / 端口 / XyEvent / rutis 封装"]
    end
    subgraph Plugins["官方插件（适配器）"]
        P1["provider-openai / anthropic"]
        P2["mcp / lsp / dap / tools / fff"]
        P3["session / compaction / context-inject / loop-policies / todo / workflow / codemode / hooks / obs"]
    end
    TUI -->|"WS /rpc"| PROTO --> SERVE
    PRINT --> RT
    EMB --> RT
    SERVE --> WIRE
    SERVE --> KERNEL --> RT
    RT --> SDK
    Plugins --> SDK
```

**三层契约**（按这个顺序读代码最顺）：

| 层 | 契约 | crate |
|---|---|---|
| 线协议 | 四象限信封（`POST /rpc` 单次请求 + `WS /rpc` 双向），方法按名字寻址 | `xylitol-protocol` |
| 应用协议 | `XyDriver` + `EventStream<XyEvent>` + `XyDriverError` | `xylitol-runtime` |
| 可替换端口 | `XyModel` / `XyTool` / `XySessionStore` … | `xylitol-plugin-sdk` |

依赖方向由 `scripts/check_crate_graph.py` 守：runtime 不依赖插件，插件之间互不 `use`，rutis 只出现在 sdk 和 kernel。

## 3. 一次轮次怎么走（`agent-core` r3382）

```mermaid
sequenceDiagram
    participant C as "Client（TUI）"
    participant S as "serve：Host 请求接纳"
    participant A as "Driver Actor（单写者）"
    participant L as "ReAct loop（runtime）"
    participant P as "插件：Model / Tool / Store"
    C->>S: JSON-RPC Command（WS）
    S->>S: 信封解析、会话槽、幂等准入
    S->>A: Command（会话信箱按序处理）
    A->>L: 绑定会话，组装上下文
    loop 每个 step
        L->>P: XyModel 请求（AgentMessage 投影）
        P-->>L: 流式输出 / tool_calls
        L->>P: 工具批（并发窗口，权限终裁在 core）
    end
    L->>L: Settle（收束 / 压缩分流）
    L->>P: XySessionStore 落盘
    A-->>S: XyEvent 流
    S-->>C: wire 事件（事实写入 journal + 带 seq 广播；delta 只实时下发）
```

要点：
- **词汇三层**：session > turn（= 一次提交，以 `AgentStart`/`AgentEnd` 为界）> step（一次模型调用 + 一批工具）。
- **单写者**：一个 runtime 绑定一个 session；忙碌时只能用 steer / follow-up 改方向；子 agent 另建隔离的 runtime。
- **journal 纪律**：只写事实事件；流式 delta 不写 journal、不占 seq；同一个 seq 永远指向同一内容（这是断线重连的基础）。
- **loop 扩展**：插件只能在七个阶段通过 `{ctx, control}` 的返回值参与（`before_llm_request` / `before_tool` / `after_tool` / `decide_continue` …）。core 始终掌握轮次边界、取消、权限终裁和落盘。

## 4. 与主流 coding agent 对照

| 维度 | **xylitol** | **Codex（app-server）** | **OpenCode** | **Claude Agent SDK / Claude Code** | **Gemini CLI** | **pi（pi-mono）** |
|---|---|---|---|---|---|---|
| 进程形态 | TUI 默认拉起并连接本机 Host；print / 嵌入可同进程 | app-server 由客户端作为子进程或守护进程拉起；IDE、桌面、CLI 共用 | `opencode serve` 后台服务，多客户端连接 | 库化的 harness，嵌进宿主进程 | 单进程 Ink TUI；ACP 模式给 IDE 用 | 极简单进程，库形态 |
| 线协议 | JSON-RPC 2.0 文本，`POST /rpc` + `WS /rpc` | JSON-RPC（JSONL），stdio / WS / UDS，双向 | HTTP REST + SSE | SDK API（进程内） | 内部；对外走 ACP | 无 / 嵌入 |
| 会话词汇 | session > turn > step | thread > turn > item | session > message > part | session > query > message | conversation > turn | session > turn |
| 审批 | core 终裁；ask gateway 走 Host 到 client | 服务端向客户端发审批请求 | 权限事件 + 客户端回应 | `canUseTool` 回调 / hooks | Once / Always tool / Always server | 简化 |
| 扩展 | 官方插件 + rutis 生命周期 + MCP + 外进程插件（只贡献工具） | MCP、skills、Code Mode | 插件（JS）、MCP、CodeMode | hooks、subagents、MCP、skills | 扩展、MCP | 扩展脚本 |
| 工具暴露 | 全量预发现，下一轮次冻结 | 目录缓存 + ToolSearch 延迟加载 | CodeMode `execute` 网关 | 默认动态 Tool Search | 全量（512 上限） | 少量内置 |
| 持久化 | 会话树 + journal（seq 可续接） | thread 可 resume / fork | 按项目的 SQLite | 会话 JSONL | checkpoint | JSONL 树 |

### 读出来的结论

1. **host / client 分离已是行业共识**：Codex app-server、OpenCode serve、ACP 都把 agent loop 放在服务端，UI 只是客户端。xylitol 的四象限信封走的是同一条路，`architecture-core-boundary` 把它固化成了规格。
2. **三层会话词汇高度趋同**：xylitol 的 turn / step 对应 Codex 的 turn / item。区别在于 xylitol 把 step 作为内部执行单位，对外事件用 `XyEvent`；Codex 把 item 直接做成线协议的一等对象（upsert）。这正是 handoff §5.7 第 3 个候选 seam「规范化工具调用事实模型」。
3. **审批走「服务端发请求、客户端回应」是主流**：xylitol 的 ask gateway 是自由问答，还不是统一审批模型（§5.7 第 2 个 seam）。Codex、ACP、MCP elicitation 都是结构化选项。
4. **工具暴露正在从全量转向延迟加载 / 网关**：Codex、Claude Code、OpenCode 都已经转了。xylitol 仍是全量加冻结，对应排期里的任务 C1。
5. **xylitol 的独特点**：
   - core 现在对 loop 扩展有硬边界：插件只能通过返回值参与，不能替换 ReAct。这属于**可演进策略面（T1）**，不是不变量，将来可能改，见 `core-surface-tiers.tmp.md`；
   - seq 不变量和 journal 纪律，这一点比大多数竞品更严格；
   - crate 依赖图有门禁守着；
   - 规格驱动（llman SDD）。

## 5. 建议的学习路径

| 顺序 | 读什么 | 为什么 |
|---|---|---|
| 1 | 根 `AGENTS.md` → `src/AGENTS.md`（crate 边界、会话 actor、三层契约） | 全局规则 |
| 2 | `llmanspec/specs/agent-core/agent-core.feature`、`architecture-core-boundary.feature` | 主干图和边界裁决 |
| 3 | `crates/xylitol-runtime/src/driver/proto.rs`（`XyDriver`）、`crates/xylitol-plugin-sdk/src/lifecycle.rs`（`XyEvent`） | 应用协议的核心类型 |
| 4 | `crates/xylitol-runtime/src/agent/runtime/react/mod.rs` | ReAct 七阶段 |
| 5 | `crates/xylitol-serve/src/occupancy/host.rs`（`handle_unary`、`dispatch_writer_unary`） | 跨进程入口 |
| 6 | `crates/xylitol-kernel/src/builtins.rs`、`occupancy/runtime.rs`、`factory.rs` | 组合根和 Driver 物化 |
| 7 | 任选一个插件：`plugins/xylitol-official-plugin-mcp`（最复杂）或 `-todo`（最小） | 看适配器怎么接端口 |
| 对照 | Codex `codex-rs/app-server-protocol`、OpenCode `packages/core`、ACP 规范 v1 | 横向对比同一问题的不同解法 |

## 6. 外部参考

- Codex app-server：https://github.com/openai/codex （`codex-rs/app-server`、`app-server-protocol`）
- OpenCode：https://github.com/anomalyco/opencode
- Claude Agent SDK：https://code.claude.com/docs/en/agent-sdk
- ACP：https://github.com/agentclientprotocol/agent-client-protocol
- MCP 2026-07-28：https://modelcontextprotocol.io/specification/2026-07-28
- 竞品细节（已逐个核实到 commit）：仓库根 `xylitol-mcp-enhancements-doc.tmp.md` §1
