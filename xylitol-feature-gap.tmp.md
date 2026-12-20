# xylitol 主流特性缺口评估

| 项 | 内容 |
|---|---|
| 更新时间 | 2026-12-20 |
| 分支 | `docs/core-boundary-map` |
| 用途 | 衡量 xylitol 相对 2026 主流 coding agent 还有哪些特性**没有交付或没有被追踪**，并给出一套可重复的评估方法 |
| 依据 | `rg` 扫描 `crates/` `plugins/` `llmanspec/specs/`、`gh issue list`（开放 FR）、`llmanspec/changes_deferred/`、两份 tmp 调研文档 |

> [!WARNING]
> 状态判断来自关键词扫描和规格标题，属于**初筛**。标了「待核」的项，立项前须读代码确认。

## 1. 评估方法（可重复执行）

### 1.1 维度与打分

| 维度 | 分值 | 判定 |
|---|---|---|
| **主流度 M** | 0–3 | 对照集（Codex、Claude Code、OpenCode、Gemini CLI、Crush、Goose）里有几家交付：0 家记 0、1–2 家记 1、3–4 家记 2、5 家及以上记 3 |
| **用户价值 V** | 0–3 | 对「个人开箱即用 coding harness」定调的直接价值 |
| **边界契合 B** | 0–2 | 2 = 已有端口或插件可承接；1 = 需要新 seam；0 = 会冲击核心不变量 |
| **代价 C** | 1–3 | 1 = 一个切片；2 = 一个 change；3 = 多个 change 或要外部依赖 |

**优先分 P = (M + V) × (B + 1) / C**

### 1.2 交付状态与追踪状态

- 交付：✅ 已交付 · 🟡 部分 · 🔬 仅调研 · ❌ 缺失 · ⛔ 刻意移除
- 追踪：`#n` 表示 GitHub FR；`cXXXX` 表示 deferred change；`tmp` 表示只在 tmp 文档里；**`—` 表示未追踪（本次关注重点）**

### 1.3 刷新流程

1. 按季度更新对照集基线（版本或 commit），参考 `xylitol-mcp-enhancements-doc.tmp.md` §1 的写法。
2. 对每个特性跑关键词扫描，再读代码确认，更新交付状态。
3. 打分排序。**P ≥ 4 且追踪为 `—`** 的项，在 roadmap #28 下开 FR。
4. 已兑现的项按 #28 维护规则迁出。

## 2. 已对齐的主流特性（不再评估）

hooks、skills、AGENTS.md 分层指令、compaction、会话 resume / fork / 会话树、MCP（含 OAuth、subscriptions）、LSP / DAP、prompt caching、图像输入、todo、workflow DAG、goal 续跑（agent-goal）、codemode、OTel 观测、host / client 分离与多会话、外进程插件、只读 subagent、token 用量显示。

## 3. 缺口清单

| 特性 | 主流参照 | xylitol 现状 | 追踪 | M | V | B | C | **P** |
|---|---|---|---|---|---|---|---|---|
| **MCP 非阻塞启动 + 工具延迟加载（Tool Search / 网关）** | Codex、Claude Code、OpenCode、Crush | 🟡 提交会被阻塞；全量暴露工具 | c1960、tmp | 3 | 3 | 2 | 2 | **9.0** |
| **Web fetch / web search 工具** | Claude Code、Codex、Gemini CLI、OpenCode、Goose | ❌ tools 插件里没找到 | **—** | 3 | 3 | 2 | 1 | **18.0** |
| **结构化审批与权限模式**（询问 / 自动编辑 / 全放行，Always tool / server） | 全部 | 🟡 有 trust 和 XyPermission（建议性），没看到模式切换和「记住选择」（待核） | handoff §5.7 #2 | 3 | 3 | 1 | 2 | **6.0** |
| **OS 级沙箱**（Seatbelt / Landlock / bwrap） | Codex、Claude Code、Gemini CLI | 🟡 domain-security 有路径级沙箱引擎；规格自认 XyPermission 不提供真正隔离 | **—** | 2 | 3 | 1 | 3 | **3.3** |
| **后台任务与长驻 shell**（后台跑 bash 或 turn，可轮询） | Claude Code、Codex | ❌（待核） | **—** | 2 | 2 | 1 | 2 | **4.0** |
| **工作区检查点 / 回退文件改动** | Claude Code `/rewind`、Gemini checkpoint、Codex undo | 🔬 有会话树，但文件级回退在评估 | #7 | 3 | 3 | 1 | 3 | **4.0** |
| **可写 subagent / 自定义 agent profile / 并行子任务** | Claude Code、OpenCode、Codex | 🟡 只有只读 subagent | c3216（部分） | 3 | 2 | 2 | 2 | **7.5** |
| **无头结构化输出**（`--output-format stream-json`，给 CI 用） | Claude Code、Codex exec、Gemini CLI | 🟡 cli-print 只有流式文本，没看到 JSON 格式 | **—** | 3 | 2 | 2 | 1 | **15.0** |
| **ACP agent 模式**（让 Zed 等 IDE 驱动） | Gemini CLI、Goose、Codex（适配器）、Claude（适配器） | 🔬 只在 handoff 里调研 | tmp | 3 | 2 | 1 | 3 | **3.3** |
| **xylitol 自身作为 MCP server** | Codex `mcp-server`、Claude `mcp serve` | ❌ | **—** | 1 | 1 | 1 | 2 | **2.0** |
| **改动评审面 / IDE diff 集成** | Claude Code IDE、Codex IDE、OpenCode | 🔬 | #75 | 3 | 2 | 1 | 2 | **5.0** |
| **GitHub 集成**（PR 评审 action、@mention 触发） | Claude Code Action、Codex cloud、Gemini Action | ❌ | **—** | 2 | 1 | 2 | 2 | **4.5** |
| **turn 结束通知**（桌面通知或终端 bell） | Claude Code、Codex、Crush | ❌（待核） | **—** | 2 | 1 | 2 | 1 | **9.0** |
| **跨会话记忆**（自动 memory，`#` 快速写入指令文件） | Claude Code、Codex memories、Gemini `/memory` | ❌（待核，现有 memory 关键词多为内存相关） | **—** | 3 | 2 | 2 | 2 | **7.5** |
| **plan mode** | Claude Code、Codex、OpenCode | ⛔ 已移除，由 workflow 和 todo 替代 | — | 3 | — | — | — | 刻意不做，须在文档写明替代路径 |
| **eval 回归基准** | Codex、OpenCode | 🔬 | #21 | — | — | — | — | 已追踪 |
| **云端 agent / Web 控制台、worktree 并行** | Codex cloud、Claude worktree | ❌ | #13（搁置） | — | — | — | — | 已追踪 |
| **多模态（音 / 视频）、Computer Use** | Gemini、Claude | 🟡 / ❌ | #17 / #18 | — | — | — | — | 已追踪 |

## 4. 结论

**未追踪、且优先分高的项，建议在 #28 下开 FR：**

1. **Web fetch / search 工具**（P 18）：每家竞品都有，用现有 tools 插件就能承接，一个切片可以交付。
2. **无头 JSON 输出**（P 15）：直接服务 CI 和 eval（#21），而且是 OAR / ACP 适配的前置。
3. **turn 结束通知**（P 9）：代价极低，体验收益明显。
4. **跨会话记忆**（P 7.5）：先定边界，是写进 AGENTS.md，还是作为会话外的存储端口。
5. **后台任务**（P 4）和 **OS 沙箱**（P 3.3）：需要新 seam，先写调研。

**已追踪但优先级应该上调：** 结构化审批（P 6），它同时是 MCP elicitation、ACP 和 OAR 三者共同的 seam，建议从 handoff 提升为正式 FR。

**刻意不做的项要在文档里写清楚：** plan mode 已移除，替代路径是 workflow 和 todo。这一点应在用户文档里说明，避免被反复当成缺口提出来。
