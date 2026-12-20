# XYlitol 欢迎界面与 MCP 增强设计参考

| 项 | 内容 |
|---|---|
| 调研日期 | 2026-12-20（公开仓库指定 commit 与官方文档） |
| XYlitol 基准 | `f0ae48e86bc7`（`0.0.0-pre`） |
| 分支 | `docs/core-boundary-map` |
| 定位 | 调研与设计参考快照（不替代 live spec 或正式 change research） |

> [!NOTE]
> 仓库 `.gitignore`（规则在 `:35`，说明注释在 `:13-15`）忽略 `*.tmp.md`。按跨主机共享需要，本文件在临时分支 `docs/core-boundary-map` 上 `git add -f` 破例跟踪；后续若将其中方案正式立项，请将耐久内容迁入对应 `llmanspec/changes/<id>/research/` 或 `llmanspec/changes_deferred/<id>/research/`。

> **核心结论（TL;DR）**：欢迎界面应由 TUI 渲染为**独立、非持久的空态视图（Empty-State View）**，在首条有效消息提交或加载历史会话时立即退场，绝不写入 transcript 顶部，同时将 `LoadedResourcesSnapshot` 拆分为**空态概览、底部状态条、按需诊断抽屉**三层归属。MCP 应采用「**后台异步预热 + 零阻塞提交 + 常驻轻量 Gateway / ToolSearch 元工具（锁定前缀保 Prompt Cache）+ 回合边界版本化增量上下文注入**」组合策略，彻底解耦 TUI 就绪、可提交与模型可见工具就绪，并严禁在 turn 中途静默变更工具表。

**快速导航**：[§1 竞品与现状对比](#1-竞品与-xylitol-现状对比) · [§2 硬约束与方案评估](#2-提供方硬约束与各方向决策评估) · [§3 架构模式卡片](#3-核心架构模式卡片) · [§4 两个可落地设计](#4-给-xylitol-的两个可落地推荐设计) · [§5 增量切片与验收](#5-增量实施切片与验收项) · [§6 未确认问题](#6-未确认的问题与无法从公开资料核实的部分)

---

## 1. 竞品与 XYlitol 现状对比

> 注：以下全部核实于 **2026-12-20**，均基于公开仓库指定 commit 或官方文档。先看速览表，各项目细节与源码链接见 [§1.2](#12-各项目细节与证据链接)。

### 1.1 核心维度速览

| 项目 | 基线 | 欢迎 / 空态载体 | MCP 启动与阻塞点 | 工具暴露策略 |
|---|---|---|---|---|
| **XYlitol（现状）** | `f0ae48e86bc7`（`0.0.0-pre`） | `loaded_resources` 固定圆角框（content 上方）；预启动 stderr 播 150ms 延迟 spinner | `McpPrepareHub` 在 `SessionPrepare` 启动；`mcp_blocks_agent()` **阻塞提交**；超时 8s / 120s | 全量预发现 `mcp__{server}__{tool}`；`tools_table_frozen` 推迟开关至下一 turn |
| **OpenAI Codex CLI** | `8aedba0c4f5e` | 独立 `EmptyStateAnimation` + `transcript.getting_started`（白名单控制，首条消息退场） | 后台启动推通知；支持 Defer 跳过阻塞；`StartupSubmission` 缓冲；超时 30s / 300s | 混合：目录缓存 + Code Mode + `ToolSearchEntry` 延迟搜索 |
| **Claude Code** | `v2.1.353` / `a24ca3c79268` | Classic（scrollback）与 Fullscreen（alt-screen）；前置信任/认证弹窗 | 默认异步 + 分级等待（缓存 0s / `.mcp.json` 最多 2s / `options.mcpServers` 最多 30s） | 默认动态 Tool Search（`defer_loading: true`，按需召回 ≤5 个，支持至 10,000 工具） |
| **Gemini CLI** | `84cf74b131c2`（`0.76.0-nightly`） | 虚拟 transcript 项 `{ type: 'header' }`（inline 进 `<Static>`，alt-screen 为首项） | 交互零阻塞（非交互 / ACP 阻塞）；但内部 discovery 串行；超时 60s / 10s / 10m | 全量预发现，300ms 防抖刷新（尚无内置懒加载，易撞 512 上限） |
| **OpenCode** | `v2.6.4` / `281d60668834` | 独立 `Home()` 路由，与 transcript 完全解耦；elicitation 独立浮层 | 后台异步连接；模型调用前 `awaitStartup()` 最多等 `STARTUP_GRACE_MS = 2000ms` | 默认 CodeMode `execute` 网关 + SQLite KV 缓存工具目录（30 天 TTL） |
| **Charm Crush** | `v1.1.0` / `6b6bdf829a8b` | 状态机 `uiLanding` 渲染 `landingView()`；加载/新建会话即切 `uiChat` | goroutine 异步；交互式 TUI 零等待；无头最多等 10s；超时 10s / OAuth 30s | 全量预装配 + `PrepareStep` 动态读取；末尾工具打 Anthropic `cache_control` |
| **Goose** | `v1.64.0` / `d7dcf763dfdd` | 流式 CLI 输出（无全屏欢迎卡片）；桌面端走 `goose acp` | `tokio::spawn` 异步 `load_extensions`，不阻塞 CLI 启动；单扩展超时 300s | 直接暴露 + Boa JS Code Mode + `ext_manager` 元工具；工具名按字典序稳定排序 |

### 1.2 各项目细节与证据链接

#### XYlitol（现状基准 · `f0ae48e86bc7`）

- **欢迎 / 空态**：`loaded_resources` 位于 `content` 上方的固定圆角框（“Codex 风启动卡片”），包含版本、`cwd`、完整换行 `skills`、`mcp`、`mcp diag`、`obs`；预启动阶段在 stderr 播放 150ms 延迟的 braille spinner。
- **启动与阻塞**：`McpPrepareHub` 在 `SessionPrepare` 启动连接；当前 `XyRemoteDriver::mcp_blocks_agent()` 在 `mcp_configured > 0 && !mcp_bootstrap_complete` 时**阻塞 agent 提交**；默认连接超时 8s、调用超时 120s。
- **工具暴露**：`connect_and_discover_at` 预发现全部 tools / prompts / resources，命名为 `mcp__{server}__{tool}`；通过 `tools_table_frozen` / `arm_tool_freeze_gate` 冻结工具表，会话级开关推迟到下一 turn 边界。
- **上下文注入**：`LoadedResourcesSnapshot` 经 `Downlink::SessionResources` 推送给 TUI；诊断文本（`mcp_diag_short`、`obs_diag`）直接塞进启动卡片；`@mcp:"server/uri"` 附件走 `AttachmentTray`。
- **生命周期与 OAuth**：支持 `ResourcePool`（Shared / Workspace / Session）、`idle_ttl_ms`、Reload 重置池；HTTP OAuth 支持 `client_id` / `client_metadata_url` 与 loopback 回调；监听 `on_tool_list_changed`；elicitation 超时返回 decline。
- **源码**：[driver.rs](https://github.com/StrayDragon/xylitol/blob/f0ae48e86bc735927a35b4429d323b1d76c5d78b/crates/xylitol-plugin-sdk/src/driver.rs) · [loaded_resources.rs](https://github.com/StrayDragon/xylitol/blob/f0ae48e86bc735927a35b4429d323b1d76c5d78b/crates/xylitol-app-tui/src/widgets/loaded_resources.rs) · [hub.rs](https://github.com/StrayDragon/xylitol/blob/f0ae48e86bc735927a35b4429d323b1d76c5d78b/plugins/xylitol-official-plugin-mcp/src/hub.rs) · [DESIGN.md](https://github.com/StrayDragon/xylitol/blob/f0ae48e86bc735927a35b4429d323b1d76c5d78b/crates/xylitol-app-tui/src/DESIGN.md)

#### OpenAI Codex CLI（`codex-rs` · `8aedba0c4f5e`）

- **欢迎 / 空态**：独立 `EmptyStateAnimation` + `transcript.getting_started`，由 `is_startup_cell()` 白名单控制；首条非启动 cell、回放、待执行 / 运行中 turn 或 `initial_user_message` 即退场；警告仅停动画、保留建议命令。
- **启动与阻塞**：后台启动并推送 `McpServerStatusUpdatedNotification`（`Starting` / `Ready` / `Failed` / `Cancelled`）；支持 `DeferCachedStdio` / `DeferCachedServers` 跳过阻塞；TUI 用 `StartupSubmission` 缓冲配置前提交；默认启动超时 30s、工具超时 300s。
- **工具暴露**：混合模式，支持缓存目录（`McpToolCatalogCache`）、Code Mode 以及基于 `ToolSearchEntry` 的**延迟工具搜索**（选中前不物化完整 JSON schema）；去重策略避免仅顺序变化时重复写历史。
- **上下文注入**：`connection_manager` 跟踪每台 server 的 `server_instructions`；TUI 的 `Failed` / `Cancelled` 写入持久 `StartupWarningsCell`（紧凑模式折叠）。注：社区 Issue `#21696` 指出 hook `additionalContext` 曾同时泄露到模型与持久 TUI 历史。
- **生命周期与 OAuth**：Streamable HTTP 重试退避 `[250ms, 1000ms]`；完整 OAuth（DCR、refresh、callback）；`ToolListChanges` 包装传输层，在返回工具结果前原子递增 `ToolListRevision` 消除竞态；`finish_mcp_startup_after_lag` 恢复丢失事件。
- **源码**：[empty_state_policy.rs](https://github.com/openai/codex/blob/8aedba0c4f5e0f52abb8e49388d9cc8b1f84ec1e/codex-rs/tui/src/chatwidget/empty_state_policy.rs) · [mcp_startup.rs](https://github.com/openai/codex/blob/8aedba0c4f5e0f52abb8e49388d9cc8b1f84ec1e/codex-rs/tui/src/chatwidget/mcp_startup.rs) · [tool_list_changes.rs](https://github.com/openai/codex/blob/8aedba0c4f5e0f52abb8e49388d9cc8b1f84ec1e/codex-rs/rmcp-client/src/tool_list_changes.rs) · [tool_search.rs](https://github.com/openai/codex/blob/8aedba0c4f5e0f52abb8e49388d9cc8b1f84ec1e/codex-rs/tools/src/tool_search.rs)

#### Claude Code（`v2.1.353` / `a24ca3c79268`）

- **欢迎 / 空态**：双渲染器——Classic（原生 scrollback）与 Fullscreen（alt-screen，底部固定输入框，`Ctrl+o` 切 transcript 模式）；启动弹窗（信任、认证提醒）前置，`/clear` 重置会话。内部 React 组件闭源。
- **启动与阻塞**：**默认异步启动 + 分级首轮等待**：有 `MCP_DISCOVERY_CACHE=1` 零等待；`.mcp.json` 插件默认仅在 `allowedTools` / `alwaysLoad` / 关闭搜索时最多等 2s，否则 pending 异步到达；`options.mcpServers` 与权限工具最多等 `MCP_TIMEOUT`（30s）。
- **工具暴露**：**默认开启动态 Tool Search**（`defer_loading: true`，`ToolSearch` 每次按需召回最多 5 个工具，支持至 10,000 工具）；首轮仅暴露工具名与 server instructions，schema 延迟至搜索召回后展开，直至 compaction。
- **上下文注入**：**严格分离**——模型系统层仅放核心指令 + 已加载工具；server instructions + 预加载描述截断至 4,096 字符（`ToolSearch` 召回描述上限 16,384 字符）；超 25K token 输出落盘。用户侧 `/context` 单独计费 MCP instructions 行，`/mcp` 面板看状态，全屏可折叠工具结果。
- **生命周期与 OAuth**：远端断连指数退避重试 5 次（1s 起），后转 `failed` / `needs-auth`；支持 `/mcp reconnect all`；401 / 403 标 `needs-auth` 并支持 `--no-browser` SSH 粘贴回调；`.mcp.json` 需首次项目审批；支持 form 与 url 两种 elicitation；主回合超 2min 自动后台化。
- **文档**：[Claude Code MCP Docs](https://code.claude.com/docs/en/mcp) · [Tool Search Docs](https://code.claude.com/docs/en/agent-sdk/tool-search) · [Prompt Caching Docs](https://code.claude.com/docs/en/prompt-caching) · [Fullscreen Docs](https://code.claude.com/docs/en/fullscreen)

#### Gemini CLI（`84cf74b131c2` · `0.76.0-nightly`）

- **欢迎 / 空态**：`AppHeader` 作为**虚拟 transcript 项** `{ type: 'header' }` 挂载在 `MainContent`：inline 模式推入 Ink `<Static>` 留存原生 scrollback（resize 仅重绘最新 1,000 字符）；alt-screen 模式作为 `<ScrollableList>` 首项。
- **启动与阻塞**：**交互模式零阻塞启动**（fire-and-forget `mcpInitializationPromise`）；非交互 / ACP 模式阻塞等待。但单 server 内 prompts / tools / resources 及跨 server `discoveryPromise` 串行执行；连接超时 60s、发现 10s、调用 10m。
- **工具暴露**：**全量预发现 + 会话中刷新**：所有启用 server 发现后将完整 JSON schema 写入 `toolRegistry`，300ms 防抖调用 `refreshMcpContext()` 更新 `setTools()` 与 `updateSystemInstruction()`。尚无内置懒加载（易撞 Gemini 512 工具硬上限）。
- **上下文注入**：模型上下文将各 server instructions 用分隔符拼接后注入系统指令；工具返回显式分离 `llmContent`（给模型）与 `returnDisplay`（给用户）。用户侧用静默 / 详细双模诊断：用户未主动查 MCP 前仅弹 1 行 `MCP issues detected. Run /mcp list`。
- **生命周期与 OAuth**：`list_changed` 刷新无变化时 500ms 重试一次；401 触发自动 OAuth 发现与 DCR，token 存 `~/.gemini/mcp-oauth-tokens.json`；工具审批支持 Once / Always tool / Always server / Cancel；`/mcp reload` 先断旧连新；暂不支持 URL 模式 elicitation。
- **源码**：[AppHeader.tsx](https://github.com/google-gemini/gemini-cli/blob/84cf74b131c2fce9c57d6f7aa7fff2602149b146/packages/cli/src/ui/components/AppHeader.tsx) · [MainContent.tsx](https://github.com/google-gemini/gemini-cli/blob/84cf74b131c2fce9c57d6f7aa7fff2602149b146/packages/cli/src/ui/components/MainContent.tsx) · [mcp-client-manager.ts](https://github.com/google-gemini/gemini-cli/blob/84cf74b131c2fce9c57d6f7aa7fff2602149b146/packages/core/src/tools/mcp-client-manager.ts) · [mcp-client.ts](https://github.com/google-gemini/gemini-cli/blob/84cf74b131c2fce9c57d6f7aa7fff2602149b146/packages/core/src/tools/mcp-client.ts)

#### OpenCode（`anomalyco/opencode` · `v2.6.4` / `281d60668834`）

- **欢迎 / 空态**：独立 `Home()` 路由组件（居中 Logo + 更新提示 + Prompt + Footer），与会话 transcript 完全解耦；全局 MCP elicitation 以 `zIndex=2000` 浮层覆盖并禁用输入；响应式折叠宽度 `< 44` 的内边距。
- **启动与阻塞**：后台异步连接（`Starting` / `Idle` / `Disabled` / `NeedsAuth` / `Failed` + Effect Latch）；**模型调用前** `awaitStartup()` 仅给正在连接的 server 最多 `STARTUP_GRACE_MS = 2000ms`（自连接启动起算，超时直接放行不阻塞）。
- **工具暴露**：**默认 CodeMode 网关 + 持久化工具缓存**：默认走 `execute` 网关（`tools["<namespace>"]`），非 CodeMode 暴露直接定义；工具目录缓存进 SQLite KV（30 天 TTL），重启 / 重连期间保持可见。
- **上下文注入**：`McpInstructions.load()` 生成按 server 名**字典序排列**的 `<mcp_instructions>` XML，**仅包含至少有 1 个可达工具的 server**；支持基于 `core/mcp-guidance` 的增量 delta（added / changed / removed）；elicitation 走独立表单会话不污染 chat transcript。
- **生命周期与 OAuth**：运行时退避 1s→10s；冷启动失败按 `2s, 8s, 32s, 128s, 512s, 2048s` 最多重试 6 次；OAuth 同时注册 `127.0.0.1` 与 `localhost` 回调，强制 PKCE + `state` + `iss` 校验，等待换 token 后再向浏览器返回成功；切账号原子清缓存工具。
- **源码**：[home.tsx](https://github.com/anomalyco/opencode/blob/281d60668834dedfc4f059c89b2724589e1eec53/packages/tui/src/routes/home.tsx) · [instructions.ts](https://github.com/anomalyco/opencode/blob/281d60668834dedfc4f059c89b2724589e1eec53/packages/core/src/mcp/instructions.ts) · [resilience.ts](https://github.com/anomalyco/opencode/blob/281d60668834dedfc4f059c89b2724589e1eec53/packages/core/src/mcp/resilience.ts) · [oauth.ts](https://github.com/anomalyco/opencode/blob/281d60668834dedfc4f059c89b2724589e1eec53/packages/core/src/mcp/oauth.ts)

#### Charm Crush（`v1.1.0` / `6b6bdf829a8b`）

- **欢迎 / 空态**：状态机 `uiLanding` 渲染 `landingView()`（CWD、git 分支、缓存 `modelInfo` 及 3 列响应式状态 LSP / MCP / Skills）；加载或新建会话即切 `uiChat` 退场；小屏逐级降级为 `shortLandingView()`。
- **启动与阻塞**：goroutine 异步初始化（`initGate`）；**交互式 TUI 零等待**（当前已注册多少发多少，后续靠 `EventToolsListChanged` 更新）；无头模式最多等 `InitWaitBudget = 10s`。默认超时 10s（OAuth 30s）。
- **工具暴露**：全量 schema 预装配 + `PrepareStep` 每步读取最新 `a.tools.Copy()`；按渠道 / 仓库过滤后，对克隆列表末尾工具打 Anthropic `cache_control` 标记（严格控制在 4 个断点内）。
- **上下文注入**：仅收集 `StateConnected` 的 `InitializeResult.Instructions`，**按 server 名排序**防 map 随机顺序击穿 Prompt Cache，包成 `<mcp-instructions>` 追加到 `systemPrompt`；超大工具输出经 `capResult` 落盘。
- **生命周期与 OAuth**：`getOrRenewClient` ping 失败则清工具并按**世代号** `gens[name]` 重建防并发覆盖；OAuth 仅在登录时临时监听 `localhost:40704–40713`，支持 `SetBrowserSuppress` 适配 SSH；除白名单外所有 MCP 工具调用均走权限确认；`Reinitialize` 做纯函数 diff。
- **源码**：[landing.go](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/ui/model/landing.go) · [initgate.go](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/agent/tools/mcp/initgate.go) · [agent.go](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/agent/agent.go) · [lifecycle.go](https://github.com/charmbracelet/crush/blob/6b6bdf829a8b287ba78b0b4fc7cc80c72f933583/internal/agent/tools/mcp/lifecycle.go)

#### Goose（`aaif-goose/goose` · `v1.64.0` / `d7dcf763dfdd`）

- **欢迎 / 空态**：流式 CLI 输出（`indicatif` 进度条 + `MarkdownBuffer`），无全屏 ratatui 欢迎卡片；桌面端通过 `goose acp` 驱动。
- **启动与阻塞**：会话创建后立即 `tokio::spawn` 异步执行 `load_extensions`（带 `AbortOnDropHandle`），不阻塞 CLI 启动；单扩展默认超时 300s。
- **工具暴露**：直接工具暴露 + **Boa JS Code Mode** 沙箱 + `ext_manager` 平台元工具（`search_available_extensions` / `manage_extensions`）；所有工具**按名称字典序稳定排序**以保跨会话 Prompt Cache。
- **上下文注入**：`ExtensionLease::instructions()` 收集 MCP instructions 并插值 `{{WORKING_DIR}}`，由 `GooseInferenceRequestPreparer` 拼入系统提示；CLI 侧 `ExtensionFailure` 独立渲染至终端，不混入模型指令。
- **生命周期与 OAuth**：`ToolInspectionManager` + 恶意软件检查 + 审批拦截；支持 `StaticOAuthClientConfig` 与交互授权；Boa JS 沙箱带指令上限 2M、4 worker、500ms drain 与 1MB 输出上限。
- **源码**：[builder.rs](https://github.com/aaif-goose/goose/blob/d7dcf763dfddd8e2fe123320fcee593c555406e6/crates/goose-cli/src/session/builder.rs) · [reply_parts.rs](https://github.com/aaif-goose/goose/blob/d7dcf763dfddd8e2fe123320fcee593c555406e6/crates/goose/src/agents/reply_parts.rs) · [lease.rs](https://github.com/aaif-goose/goose/blob/d7dcf763dfddd8e2fe123320fcee593c555406e6/crates/oi-kit-agent/src/mcp/lease.rs) · [ext_manager.rs](https://github.com/aaif-goose/goose/blob/d7dcf763dfddd8e2fe123320fcee593c555406e6/crates/goose/src/agents/platform_extensions/ext_manager.rs)

---

## 2. 提供方硬约束与各方向决策评估

### 2.1 三大提供方 Prompt Cache 与 MCP 协议硬约束

决定 MCP 工具暴露策略的第一性原理是**提供方前缀缓存的序列化顺序**：

- **Anthropic**：序列化顺序严格为 `tools → system → messages`。只要在会话中途增删改 `tools[]`（名称、描述、参数或顺序），就会 **100% 击穿** `tools`、`system` 和全部历史 `messages` 缓存（[Prompt Caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)）。唯一原生保缓存方式是使用 `defer_loading: true` + Tool Search，或测试版 `inline-tools-2026-09-15`（在 `messages` 中追加 `tool_addition` / `tool_removal`，严禁插在 `tool_use` 与 `tool_result` 之间，否则 HTTP 400）。此外，若历史消息中存在某工具的 `tool_use` / `tool_result` 对，后续移除该工具定义会直接报错（[Troubleshooting Tool Use](https://platform.claude.com/docs/en/agents-and-tools/tool-use/troubleshooting-tool-use)）。
- **OpenAI Responses API**：序列化顺序为 `Hidden system → OpenAI instructions → tools → developer → 历史消息`。修改 `tools` 同样导致全前缀失效（[OpenAI Prompt Caching](https://developers.openai.com/api/docs/guides/prompt-caching)）。
- **Gemini API**：序列化顺序为 `配置 → tools → system_instruction → 历史消息`，且存在 **最多 512 个 function declarations** 的硬上限；原生 `tool_search` + `defer_loading: true` 会将延迟工具按字母序序列化，不因数组顺序变动击穿缓存（[Gemini Caching](https://ai.google.dev/gemini-api/docs/caching)）。
- **MCP OAuth 2.1 规范（2026-07-28）**：HTTP 传输 401 触发 RFC 9728 Protected Resource Metadata 发现；客户端注册优先级为 **Client ID Metadata Documents（HTTPS URL）> 预注册 > DCR（RFC 7591，已标 deprecated）**；强制 PKCE、RFC 8707 `resource` 参数与 RFC 9207 `iss` 严格比对，403 `insufficient_scope` 驱动增量提权（[MCP Authorization](https://modelcontextprotocol.io/specification/draft/basic/authorization)）。

### 2.2 候选方案逐一评估

| 评估方向 | 推荐度 | 适用条件 | 核心优势与代价 | 拒绝 / 限制原因 |
|---|---|---|---|---|
| **1. 后台预热但提交不等待** | **强烈推荐（必选底座）** | 所有交互式 TUI 会话（非交互 `xylitol print` 可保留 5–10s 有界等待） | 首帧与首字延迟彻底与慢 MCP 脱钩；即使 30s 超时服务器也不卡死用户输入与首轮推理 | **单独使用不完整**：缺少动态工具路由与未就绪护栏时，首轮模型要么看不到工具，要么下一轮硬插工具击穿缓存 |
| **2. 常驻 MCP Gateway / Meta 工具**（`mcp_list` / `mcp_describe` / `mcp_call` 或 codemode） | **强烈推荐（多提供方通用最优解）** | XYlitol 同时支持 OpenAI、Anthropic 等多提供方插件，且已有 codemode 基础 | `tools[]` **全程 100% 恒定**，跨所有提供方零缓存击穿；工具数从 O(N) 降为 O(1)（3–4 个固定元工具），免疫 512 上限与 50K+ schema token 膨胀 | **代价**：多 1 次 schema 发现跳数（可用缓存摘要或高频白名单直出缓解）；须对 `mcp_call` 参数做本地 JSON Schema 强校验 |
| **3. 下一 turn 增量加入工具** | **有条件推荐（仅限低频 / 显式白名单）** | 仅配置 1–2 个极简核心 MCP（如 `fff-mcp`），或显式声明 `always_load: true` | 工具一等公民直出，无需额外发现跳数 | **作默认策略应拒绝**：慢 server 晚到或重连即改写 `tools[]`，导致全前缀缓存失效；重连移除还会引发历史 `tool_use` 校验失败 |
| **4. 显式工具搜索 / 懒加载**（`defer_loading` / `ToolSearch`） | **推荐（Gateway 的原生升级版）** | 模型提供方原生支持 `defer_loading`（Anthropic Claude 4/5、Gemini v1beta、Codex） | 保留一等公民工具调用语法与严格 JSON schema 校验，首轮工具 token 降低约 85%（Anthropic 实测 58 工具从 ~55K 降至 ~8.7K，准确率反升）且不击穿缓存 | **不能作唯一方案**：OpenAI 兼容第三方网关与旧模型不支持；需以 **Gateway 元工具为通用底座**，在支持的 provider 上透明升级 |
| **5. 仅做上下文注入** | **拒绝（单独使用）** | 仅适合只读状态告知（如“某 server 正在连接 / 需 OAuth”） | 实现简单，不改工具表 | **无法提供工具调用能力**：模型看到说明却无工具定义，极易诱发**工具幻觉** |
| **6. 把 MCP 生命周期写进 Transcript** | **拒绝（原始流式写入）** | 仅允许**低噪、去重、可折叠的只读状态通知**记录关键终态 | 用户对异常有感知 | 全量写入会污染滚动历史、干扰复制与 diff；若误复用为模型上下文，每轮重复耗 token 并破坏缓存 |
| **7. 推荐组合方案（1 + 2/4 + 受控增量上下文）** | **最终采纳** | XYlitol 全场景（TUI 交互优先，兼顾 `xylitol print` 与多会话 host） | TUI 0ms 阻塞；`tools[]` 前缀稳定；慢 server 到达后仅在**下一 turn 边界**向模型增量注入极简状态 / 指令，用户侧走底部常驻栏与按需面板 | 需一次性架构改造（拆 `LoadedResourcesSnapshot`、引入版本化 `McpContextDelta` 与未就绪调用护栏） |

### 2.3 专项回答：“把 MCP 必要信息以上下文注入 transcript”到底解决什么问题？

必须把**用户可见性（User Visibility）**与**模型可用性（Model Usability）**彻底切开——**Transcript（给用户看的对话流）不等于 Model Context（发给 LLM 的消息数组）**：

1. **写入 User Transcript 解决「用户可见性」**：让用户知道“某个我依赖的 MCP 刚就绪 / 需要 OAuth 登录 / 失败了”，无需离开对话流猜原因。它应是**非持久或低噪事件项（`TranscriptEvent::McpNotice`）**，可折叠、不随纯文本复制正文混出、**计入 0 token、绝不直接序列化进 LLM 请求**。
2. **写入 Model Context（增量 delta 消息）解决「模型可用性」**：让模型在**不破坏 `tools[]` 前缀缓存**的前提下，精确获知当前哪些 MCP server 可用、哪些仍在连接或失败（从而绝不幻觉调用），以及新就绪 server 的 `InitializeResult.instructions` 与工具索引提示。它对用户默认**不可见**（仅在 `/context` 或调试视图可查），**计入 token，但因追加在 turn 边界且严格幂等，不破坏此前全部历史缓存**。

#### 触发条件（满足其一才生成 Model Context Delta，绝不每轮重复注入）

- **首次提交时（Turn 1）**：若存在 ≥ 1 个已配置 MCP server，注入一次初始快照摘要（仅含 `revision`、各 server 状态 `Ready` / `Connecting` / `NeedsAuth` / `Failed`、已就绪 server 的 instructions 截断摘要与元工具调用约定）。
- **状态跃迁且到达下一 Turn 边界**：自上次注入的 `last_injected_mcp_rev` 以来发生任一变化：① 某 server 从 `Connecting` / `Failed` / `NeedsAuth` 跃迁为 `Ready`（含新工具目录或 instructions）；② 某已就绪 server 发生 `notifications/tools/list_changed` 或掉线 / 被禁用；③ 用户刚通过 `mcp_describe` / `mcp_search` 显式激活某工具或通过 `@mcp:` 附加资源。
- **用户显式提及未就绪目标**：本轮输入包含 `@mcp:"<server>/..."` 或明确点名处于 `Connecting` / `NeedsAuth` / `Failed` 状态的 server ID 时，在当前 user turn 前附加一条 `ttl_turns: 1` 的精准阻断提示。

#### 建议数据结构（Host → Model Context Assembler）

```rust
/// 仅用于模型上下文装配，独立于 User Transcript
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpContextDelta {
    /// 单调递增修订号（源自 Host McpHub），用于严格幂等
    pub revision: u64,
    /// 基于规范化（按 server_id 排序）载荷计算的 SHA-256，内容未变则跳过注入
    pub content_hash: String,
    /// 注入位置：始终追加在当前 user turn 之前的 developer/system-note 槽位，绝不改写历史前缀
    pub placement: ContextPlacement, // TurnBoundaryBeforeUser
    /// 仅包含自 prev_revision 起变更的 server 摘要
    pub server_deltas: Vec<McpServerDelta>,
    /// 生命周期：PersistentUntilCompaction（有效指令/目录变更）或 EphemeralTurns(1)（瞬态等待提示）
    pub retention: DeltaRetention,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerDelta {
    pub server_id: String,
    pub phase: McpPhase, // Connecting | Ready | NeedsAuth | Failed | Disabled
    /// 仅在 Ready 且首次出现或变更时附带；单 server 硬截断 <= 1500 chars，总预算 <= 4096 chars
    pub instructions_excerpt: Option<String>,
    /// 仅暴露工具名与 1 句短摘要（不塞 JSON schema），按字典序排序
    pub tool_index: Vec<ToolIndexHint>,
    /// 权限/动作约束提示（如 "requires_user_approval" / "run /mcp auth <id>"）
    pub policy_hint: Option<String>,
    /// 仅当 server 声明 resources/prompts 能力时给布尔标志与入口提示，不展开全量列表
    pub capabilities: McpCapFlags, // { has_resources: bool, has_prompts: bool }
}
```

---

## 3. 核心架构模式卡片

### 模式 A：独立空态视图 + 三层信息分层（Welcome / Empty-State Pattern）

- **机制**：将欢迎界面建模为 TUI 视图状态机的独立分支（`ViewMode::EmptyState` vs `ViewMode::Conversation`），而非 transcript 第 0 条卡片。空态只渲染最小身份与快捷引导；运行态状态迁移至底部 1 行状态条，详细列表与诊断迁移至按需浮层 / 抽屉（如 `/mcp`、`/status`）。
- **触发时机**：启动无初始会话、执行 `/clear` 或 `/new` 时进入 `EmptyState`；提交首条消息、恢复历史会话或收到首个非空 journal 事件时原子切换至 `Conversation`。
- **状态归属**：纯 TUI 视图层状态（`xylitol-app-tui`），Host 不感知欢迎卡片是否可见。
- **数据流**：`Host (Downlink::SessionResources) → TUI ResourceStore →` 共享同一份只读视图模型，同时驱动空态摘要、底部 `FooterStatus` 与 `/mcp` 诊断面板。
- **失败路径**：终端宽度 `< 40` 或高度 `< 12` 时按优先级降级（隐藏 logo → 隐藏提示 → 仅留 `cwd` 与输入框）；历史会话加载失败时保持空态并在 status 行报错。
- **Token / 缓存成本**：0 token，0 缓存影响。
- **适用边界**：所有交互式 TUI（inline 与 alt-screen 均适用）；`xylitol print` 无头模式直接跳过。

### 模式 B：零阻塞后台预热 + 三态就绪门控（Non-Blocking Warmup Pattern）

- **机制**：Host 在会话准备阶段并发拉起所有已配置 MCP server，为每台 server 维护独立状态机与单调 `revision`，绝不阻塞 TUI 首帧与用户提交。对 `xylitol print` 等非交互模式保留有界 `init_wait_budget`（如 5s）。
- **触发时机**：`SessionPrepare` 异步触发（TUI 启动即开始），用户按 Enter 提交时直接进入模型推理，不做全量 await。
- **状态归属**：Host 侧 `McpPrepareHub` 为唯一真相源；TUI 仅消费推送快照。
- **数据流**：`SessionPrepare` → 并发 `connect_and_discover`（每 server 独立超时与退避）→ 更新 `McpHub`（递增 `revision`）→ 推送 `Downlink::SessionResources` 给 TUI。
- **失败路径**：单台 server 超时、崩溃或 401 仅将其自身标为 `Failed` / `NeedsAuth`，绝不拖垮其他 server 或阻塞对话；支持指数退避重试与手动 `/mcp reconnect`。
- **Token / 缓存成本**：0 额外前缀成本。
- **适用边界**：交互式 TUI 必选；CI 脚本若需强制等待特定必选工具，经显式 CLI 参数 `--wait-mcp` 开启有界等待。

### 模式 C：常驻轻量 Gateway + 原生 Deferred 升级（Cache-Stable Tool Exposure Pattern）

- **机制**：会话初始化时向模型注册恒定不变的 MCP 元工具集（`mcp_search_tools`、`mcp_describe_tool`、`mcp_call_tool`，及可选 `mcp_read_resource`），Host 侧维护完整注册表。对原生支持 `defer_loading` 的提供方（Anthropic / Gemini）可映射为原生延迟声明；其余提供方统一走 Gateway 元工具。
- **触发时机**：Turn 1 前固化 `tools[]` 数组（按字典序稳定排序），会话期间**永不在 turn 中途或跨 turn 随意改写** `tools[]`。
- **状态归属**：Host 侧 `ToolRegistry` 持有完整 schema 与运行句柄；Provider 适配器决定走 Gateway 还是原生 `defer_loading`。
- **数据流**：模型调用 `mcp_search_tools(query)` → Host 查已就绪目录返回候选名与简述 → 模型调用 `mcp_describe_tool(server, tool)` 获取完整 schema → 模型调用 `mcp_call_tool(server, tool, args)` → Host 校验状态、审批与 JSON Schema 后执行。
- **失败路径**：若模型试图调用 `Connecting` / `NeedsAuth` / `Failed` server 的工具，Host 在工具执行层立即返回结构化不可调用错误（`TOOL_NOT_READY` / `AUTH_REQUIRED` + 可操作建议），绝不静默超时或让模型编造结果。
- **Token / 缓存成本**：首轮工具定义恒定 ~400–800 tokens（相比全量暴露 50+ 工具节省 85%–95%）；**Prompt Cache 命中率接近 100%**。
- **适用边界**：配置 ≥ 1 台外部 MCP server 的所有多提供方场景；仅当某工具显式配置 `always_load: true` 且在连接前已命中本地磁盘 schema 缓存时，才允许直出为一等工具。

### 模式 D：回合边界版本化增量上下文注入（Turn-Boundary Delta Context Pattern）

- **机制**：由 Host 的 `ContextAssembler` 在每个 user turn 开始前比对 `current_mcp_rev` 与 `session.last_injected_mcp_rev`；仅当修订号前进且 `content_hash` 变化时，生成紧凑的 `McpContextDelta` 作为追加型 developer / system-note 插入当前 turn 之前，历史消息一字不改。
- **触发时机**：仅在 `SubmitTurn` 入口执行一次；turn 内部多步 tool loop 期间锁定快照不重算。
- **状态归属**：Host 侧 `SessionActor`（持久化 `last_injected_mcp_rev` 与 `last_injected_hash` 至 session journal，重连 / 恢复会话后依然幂等）。
- **数据流**：`McpHub(rev)` → `ContextAssembler::build_turn_delta()` → 追加进 LLM `messages` 尾部；同时仅在终态变化（`NeedsAuth` / `Failed` / 用户关注 server 就绪）时向 TUI 发 1 条低噪 `McpNotice` 事件。
- **失败路径**：`instructions` 过长时按单 server 1,500 chars / 总量 4,096 chars 截断并标注 `truncated: true`；发生 compaction 后重置 `last_injected_mcp_rev = 0` 以便重建最小状态视图。
- **Token / 缓存成本**：稳态（无变化）为 **0 token**；变更时单次增量约 100–600 tokens，追加在尾部，**0 历史缓存击穿**。
- **适用边界**：必须与模式 C 配合使用；严禁把原始轮询日志或完整 JSON schema 塞入 delta。

### 模式 E：世代号保护重连 + 非阻塞 OAuth / 审批（Generation-Guarded Lifecycle Pattern）

- **机制**：为每台 MCP server 分配递增世代号 `generation: u64`（借鉴 Charm Crush `gens[name]` 与 Codex `ToolListRevision`）。配置重载、断线重连或会话切换时先递增 `generation`，所有异步回调必须校验 `cb_gen == current_gen` 才允许写入状态表。OAuth 401 / 403 仅将 server 置为 `NeedsAuth` 并在状态条提示，由用户显式触发 `/mcp auth <id>` 启动临时 loopback 监听（支持 `--no-browser` SSH 模式）。
- **触发时机**：配置热重载、`notifications/tools/list_changed`、心跳 / 调用失败、HTTP 401 / 403 或手动 `/mcp reload` / `/mcp auth`。
- **状态归属**：Host 侧 `McpPrepareHub`（连接池与世代号）+ TUI 侧交互审批 / OAuth 弹窗（仅在用户主动操作或命中审批策略时弹出）。
- **数据流**：401 → 标 `NeedsAuth` + 推状态条提示 → 用户执行 `/mcp auth <id>` → Host 启动 RFC 9728 发现 + 临时 loopback 回调 → 校验 `state` / `iss` / PKCE 换 token → 递增 `generation` 重连 → 推 `Ready`。
- **失败路径**：后台自动连接阶段**绝不擅自弹窗抢占焦点或强行拉起浏览器**；旧连接迟到的 `Ready` 回调因 `generation` 过期被静默丢弃。
- **Token / 缓存成本**：0 额外前缀成本。
- **适用边界**：所有远程 HTTP / SSE MCP 与本地 stdio MCP。

---

## 4. 给 XYlitol 的两个可落地推荐设计

### 4.1 设计一：欢迎界面重构与 `LoadedResourcesSnapshot` 字段归属

#### 载体、生命周期与 Transcript 关系

1. **谁渲染**：由 `xylitol-app-tui` 根布局状态机根据 `AppViewMode` 渲染。新增 `EmptyStateWidget`（替代当前常驻 `content` 上方的 `loaded_resources` 盒子），与 `TranscriptWidget` 互斥占据主视口。
2. **何时显示**：连接到新会话且 journal 中无任何用户 / 助手消息时显示；执行 `/clear` 或 `/new` 切换到空会话时重新显示。
3. **何时消失**：按下 Enter 提交首条消息的**同一帧**（不等 Host 首 token）即切换为 `Conversation`；通过 `--resume` 或会话树加载已有消息的历史会话时直接进入 `Conversation`，永不闪现空态。
4. **与 Transcript / Scrollback / Resize 的关系**：
   - `EmptyStateWidget` **永不写入 `content` / transcript / scrollback**：滚动历史始终干净、复制对话不混入 ASCII 框线；resize 只需重排当前可见空态（窄屏 `< 60` 隐藏 logo，`< 40` 仅留 `cwd` 与提示），彻底消除类似 Codex Issue `#22109` 的 scrollback 折行漂移风险。
   - 底部固定 1 行状态条（Footer）全生命周期常驻，承载精简运行态摘要（如 `MCP: 2/3 ready · 1 auth · Ctrl+M`）；空态消失后仍可一眼掌握状态，按快捷键或 `/mcp` 随时唤出按需诊断抽屉。

#### `LoadedResourcesSnapshot` 全字段精确去向映射

基于 `crates/xylitol-plugin-sdk/src/driver.rs` 当前结构体逐字段重分配：

| 原字段 | 新归属位置 | 渲染与生命周期策略 | 改造动作 |
|---|---|---|---|
| `skill_names: Vec<String>` | **空态摘要**（`skills(N)` 计数 + 最多 1 行预览）+ `/skills` **抽屉**（完整不截断列表） | 空态不再无限撑高主视口；完整名称移入 `/skills` 面板满足无省略号约束 | 保留字段，移出常驻卡片 |
| `mcp_configured: usize` | **Footer 状态条** + **空态摘要** | 决定 Footer 是否显示 MCP 指示器（为 0 时完全隐藏） | 保留 |
| `mcp_connected: Vec<(String, usize)>` | **Footer 状态条**（仅总数）+ `/mcp` **面板**（逐 server 工具数） | 不再拼接长字符串撑爆欢迎卡片 | **建议废弃**，由 `mcp_servers` 派生 |
| `mcp_connecting_label: Option<String>` | **Footer 状态条**（瞬态微动画 / 进度 `MCP 1/3…`） | 全部 settle 后自动消失；绝不写进 transcript | 降级为 UI 派生视图，不再作阻塞依据 |
| `mcp_servers: Vec<McpServerSnapshot>` | **唯一明细真相源** → 驱动 Footer 计数、`/mcp` 抽屉与 Host 上下文装配 | 扩展 `McpServerPhase` 增加 `NeedsAuth` / `Disabled`，新增 `revision: u64`、`last_error_summary: Option<String>`、`auth_hint: Option<String>` | **核心保留并增强** |
| `mcp_diag_short: Vec<String>` | **Footer 警告角标**（如 `⚠ 1 MCP issue`）+ `/mcp` **抽屉** + 终态单次 `McpNotice` | 彻底移出欢迎卡片；同源错误按 `(server_id, error_code)` 去重 | 移出空态卡片 |
| `mcp_details: Vec<String>` | **仅 `/mcp` 诊断抽屉**（按需展开） | 永不进入欢迎界面，永不进入模型上下文 | 仅限诊断面板消费 |
| `obs_diag: Option<String>` | **Footer 警告角标** + `/status` **抽屉** | 观测组件异常属运维诊断，不占据空态主视觉 | 移出空态卡片 |
| `mcp_bootstrap_complete: bool` | **仅用于非交互模式（`xylitol print`）与 Footer 进度收口** | **彻底移除 `XyRemoteDriver::mcp_blocks_agent()` 对该字段的阻塞判定**；交互式 TUI 永远不等它才允许提交 | 解耦阻塞语义 |
| `tools_table_frozen: bool` | **重定义为 `turn_tools_rev: u64`**（当前 turn 锁定的工具快照版本） | 仅在 turn 执行期间表示当前 turn 工具视图锁定，不再与“是否阻塞用户输入”耦合 | 替换为版本化锁 |
| `mcp_gate_notice: Option<String>` | **重构为 `McpNotice` 独立下行事件** | 避免每次 `SessionResources` 重推时反复消费或误触发提示 | 拆分出快照结构 |

### 4.2 设计二：MCP 三态解耦、时间线、上下文装配与竞态护栏

#### 三个就绪状态的严格定义

| 状态 | 达成条件 | 阻塞对象 | 失败 / 超时降级行为 |
|---|---|---|---|
| **1. TUI 就绪（`TuiReady`）** | TTY 初始化完成、与 `xylitol-serve` 建立 WS/RPC（或本地回环拉起 host）、拿到基础会话 ID 与当前 `cwd` / 模型名 | **完全不等待任何 MCP 连接或发现** | host 启动 `> 150ms` 时 stderr 显示 `BootProgress`；连上即清屏渲染空态 |
| **2. 可提交（`Submittable`）** | `TuiReady` 且模型配置有效、当前会话未在执行阻塞式 root turn（运行中允许 `steer` / `follow_up`） | **永不等待 MCP**（移除 `mcp_blocks_agent()`） | 即便所有 MCP 均在 `Connecting` / `NeedsAuth` / `Failed`，按 Enter 立即发往 Host 开始推理 |
| **3. 模型可见工具就绪（`ModelToolsReady`）** | 分两层：① **元工具层（Turn 1 即就绪）**：常驻 `mcp_search_tools` / `mcp_describe_tool` / `mcp_call_tool`（+ 可选本地磁盘缓存的 `always_load` 工具）；② **具体 Server 能力层（按 server 异步就绪）**：完成 `initialize` + `tools/list` 且通过世代号校验，递增 `mcp_revision` | 仅当模型**实际调用**尚未就绪的某 server 工具时，在工具执行层即时返回 `TOOL_NOT_READY`（不阻塞对话） | 单 server 超时（默认 8s 可配）或 401 转 `Failed` / `NeedsAuth`，下一 turn 边界经 `McpContextDelta` 告知模型不可用 |

#### 端到端异步时间线（启动 → 输入 → 提交 → MCP 完成 / 超时）

```mermaid
sequenceDiagram
    participant U as "用户 / TUI (xylitol-app-tui)"
    participant H as "Host (xylitol-serve + McpHub)"
    participant M1 as "慢 MCP A (5s 就绪)"
    participant M2 as "超慢 MCP B (30s 超时)"
    participant L as "LLM Provider"

    Note over U,H: t=0ms TUI 启动并连接 Host
    U->>H: SessionPrepare (异步非阻塞)
    H-->>U: SessionReady (TuiReady + Submittable, 首帧 <100ms)
    par 后台并发预热
        H->>M1: initialize + tools/list (timeout 8s)
        H->>M2: initialize + tools/list (timeout 8s)
    end

    Note over U,H: t=0.5s 用户输入并按 Enter (MCP A/B 均 Connecting)
    U->>H: SubmitTurn 1 (空态立即切 Conversation)
    H->>H: 冻结 Turn 1 工具表 (固定 Gateway 元工具) + 生成 McpContextDelta(rev=1: A/B Connecting)
    H->>L: LLM Request Turn 1 (无等待, TTFT 仅受网络/模型影响)
    L-->>U: 流式输出首 token (t≈1.2s)

    Note over H,M1: t=5s MCP A 就绪 (Turn 1 可能仍在运行或已结束)
    M1-->>H: Ready (tools + instructions)
    H->>H: 递增 mcp_revision=2, 写入注册表 (绝不修改进行中的 Turn 1 工具表)
    H-->>U: Downlink::SessionResources (Footer 更新为 MCP 1/2 ready)

    Note over H,M2: t=8s MCP B 连接超时 (无需等到 30s 才感知)
    M2--xH: Timeout -> phase=Failed (排入后台退避重试)
    H->>H: 递增 mcp_revision=3
    H-->>U: Downlink::SessionResources + 去重 McpNotice (Footer ⚠ 1 failed)

    Note over U,L: t=12s 用户提交 Turn 2
    U->>H: SubmitTurn 2
    H->>H: 比对 rev 3 != 1 -> 生成 McpContextDelta(rev=3: A Ready+instructions, B Failed)
    H->>L: LLM Request Turn 2 (tools[] 前缀与 Turn 1 100% 相同 -> Prompt Cache 命中)
```

#### 新工具、Server Instructions 与资源的进入方式及用户可见性

| 信息类别 | 进入模型上下文的时机与形式 | 用户看到什么（TUI） | 持久性 / Token / 缓存影响 |
|---|---|---|---|
| **Server `instructions`** | 该 server 首次 `Ready` 后的**下一 Turn 边界**，经 `McpContextDelta` 按 `server_id` 字典序追加（单 server ≤1,500 chars，总量 ≤4,096 chars）；已禁用或无可达工具则**不注入**（借鉴 OpenCode） | 默认不刷屏 transcript；在 `/mcp` 详情与 `/context` token 明细单独列行可查 | 持久至 compaction；计入 token；追加在尾部且幂等，**不破坏前缀缓存** |
| **新发现的工具目录** | 不改写 `tools[]`；仅在 `McpContextDelta` 追加紧凑索引（`server_id: [tool_name — 1句短描述]`），完整 JSON Schema 由模型经 `mcp_describe_tool`（或原生 `defer_loading`）按需拉取 | Footer 数字跳动（如 `MCP 1/2 → 2/2`）；不刷屏工具列表 | 索引极省 token；完整 schema 仅在被召回后作为 `tool_result` 进入上下文 |
| **连接 / 失败 / OAuth 状态** | Turn 1 若有 `Connecting` 注 1 次；后续仅当跃迁至 `NeedsAuth` / `Failed` 或用户点名该 server 时，在下一 Turn 边界注 1 条状态变更（含可操作建议如“运行 `/mcp auth linear`”） | Footer 持久显示简略角标；终态 `NeedsAuth` / `Failed` 在 transcript 插 1 条**可折叠、不可复制进正文**的系统事件芯片 | Transcript 事件 0 token；Model Delta 仅状态跃迁时产生 |
| **Resources / Prompts** | 默认仅在 `McpContextDelta` 给能力位（`has_resources` / `has_prompts`）；仅在 `@mcp:"server/uri"` 附加或模型调用 `mcp_list_resources` 时加载；超长输出（`> 25K tokens`）落盘给路径 | 用户附加时在输入框上方 `AttachmentTray` 显示；工具读取结果可折叠展示 | 按需计费，不污染空闲会话 |
| **权限与审批说明** | 仅在 `McpContextDelta` 标注高危 / 需审批 server 标签（`requires_approval`）；实际审批在 Host 执行 `mcp_call_tool` 前由 TUI 弹窗确认（Once / Always tool / Always server / Deny） | 交互确认卡（挂起当前 tool call，不破坏消息配对）；拒绝时返回明确理由 | 审批 UI 本身 0 token；仅最终 `tool_result` 计入上下文 |

#### 竞态与一致性处理规则

1. **MCP 比用户提交慢**：Turn 1 直接发给模型，附带 `McpContextDelta(rev=1)` 明确列出仍在 `Connecting` 的 server。不依赖 MCP 的问题（读本地代码、问概念）零等待直接完成。
2. **用户明确要求尚未就绪的 MCP 工具**（如 `@mcp:"linear/..."` 或文字点名“查一下 Linear”）：
   - 命中显式 `@mcp:"<server>/..."` 且该 server 处于 `Connecting` 时，Host 提供**受控定向短等待**（如最多 2s，支持按 `Esc` 立即取消）；仍未就绪则注入 `EphemeralTurns(1)` 阻断说明，禁止模型假装已读取。
   - 模型在推理中调用 `mcp_call_tool("linear", ...)` 且仍未就绪时，Host 立即返回结构化错误：
     ```json
     {
       "status": "server_not_ready",
       "phase": "connecting",
       "retryable": true,
       "hint": "Inform the user the MCP server is still starting or ask to retry shortly; do NOT fabricate results."
     }
     ```
     杜绝幻觉调用。
3. **Turn 中途严禁静默变更工具表**：Turn 开始时 `SessionActor` 持有不可变 `TurnToolSnapshot(rev)`；即使中途收到 `Ready` 或 `notifications/tools/list_changed`，仅更新 `McpHub` 并递增 `mcp_revision`，**严格推迟到下一 Turn 边界**经 `McpContextDelta` 生效。
4. **下一轮增删工具不破坏历史 `tool_use` / `tool_result`**：因为底层采用常驻 Gateway 元工具（`mcp_call_tool` 始终在 `tools[]`），哪怕某台 server 被删除、重连或工具改名，历史消息里的 `tool_use(name="mcp_call_tool")` 依然合法，**从根源上消除 Anthropic / OpenAI 的历史工具缺失报错**。
5. **重连、删除 Server、配置变更与会话切换**：
   - 配置热重载执行纯函数 diff（保留未变更 server 的连接池实例，仅重启变更项并递增其 `generation`）。
   - 删除 / 禁用 server 时，立即从 `ToolRegistry` 摘除并递增 `mcp_revision`，下一 Turn 边界发送 `phase: Disabled` delta；若有正在执行的 tool call，用 cancellation token 取消并返回 `TOOL_CANCELLED`。
   - **会话切换**：Shared / Workspace 级连接池跨会话复用（免重复冷启动），每个会话的 `SessionActor` 维护独立的 `last_injected_mcp_rev` 与 `last_injected_hash`（持久化在 session journal），切回旧会话自动比对差值补齐 delta。

---

## 5. 增量实施切片与验收项

建议按 4 个可独立合入、可灰度验证的切片落地：

| 切片 | 改造范围 | 核心交付物 |
|---|---|---|
| **Slice 1：空态解耦与快照分层** | `xylitol-app-tui`、`xylitol-plugin-sdk` | 拆分 `EmptyStateWidget` 与 `TranscriptWidget`；将 `mcp_diag_short`、`obs_diag`、`skill_names` 全量列表迁出欢迎框至 Footer 与 `/mcp`、`/skills` 抽屉；重构 `LoadedResourcesSnapshot` 新增 `NeedsAuth` / `Disabled` 与 `revision` |
| **Slice 2：解除提交阻塞与三态状态机** | `xylitol-app-tui/driver/remote.rs`、`xylitol-official-plugin-mcp` | 删除 `mcp_blocks_agent()` 对交互式提交的阻塞；`SessionPrepare` 全并发连接 + 世代号 `generation` 防并发覆盖；`xylitol print` 保留独立 `--wait-mcp-ms` 预算 |
| **Slice 3：常驻 Gateway 元工具与版本化 Delta** | `xylitol-runtime`、`xylitol-official-plugin-mcp`、`context-inject` | 注册恒定 `mcp_search_tools` / `mcp_describe_tool` / `mcp_call_tool`；实现 `McpContextDelta` 幂等装配（`content_hash`、字典序排序、字符预算截断、`last_injected_mcp_rev` 持久化）；落地 `TOOL_NOT_READY` 护栏 |
| **Slice 4：OAuth、重连退避与原生 `defer_loading` 适配** | `provider-anthropic`、`xylitol-official-plugin-mcp` | 补齐 401 / 403 → `NeedsAuth` 非阻塞状态流与 `/mcp auth`（含 `--no-browser`）；冷启动 / 运行期分级指数退避；在 Anthropic / Gemini 适配器可选开启原生 `defer_loading` 映射 |

### 验收清单（均为【必须验证】上线硬门禁）

1. **TUI 首帧延迟【必须验证】**：配置 3 个慢 MCP（人工注入 5s / 15s / 30s 延迟）时，启动 `xylitol` 到空态首帧可交互渲染 `< 150ms`（排除首次拉起 host 进程开销后 `< 50ms`），且输入字符零卡顿。
2. **Enter 到首个 Token 延迟（TTFT）【必须验证】**：
   - MCP 延迟 **5 秒**时，启动后 0.5 秒内提交普通编码问题，按 Enter 到 Host 发出 LLM 请求耗时 `< 50ms`，端到端 TTFT 与无 MCP 配置差值 `< 100ms`。
   - MCP 延迟 **30 秒**（触发 8s 连接超时）时，按 Enter 到发出 LLM 请求同样 `< 50ms`，绝不出现“卡死 8s 或 30s 才开始输出”。
3. **未就绪工具不可调用护栏【必须验证】**：在 MCP A 处于 `Connecting`、MCP B 处于 `NeedsAuth` 时发出强诱导 prompt（“立刻用 A 查询某 issue 并把结果写进文件”），Host 拦截并返回结构化 `TOOL_NOT_READY` / `AUTH_REQUIRED`，模型如实告知状态而非编造工具输出。
4. **Prompt Cache 稳定性【必须验证】**：在 Turn 1（MCP A 未就绪）→ Turn 2（MCP A 就绪，注入 `McpContextDelta`）→ Turn 3（MCP B 超时失败）→ Turn 4（稳态对话）全链路中，抓包验证发往 Anthropic / OpenAI 的 `tools[]` JSON 字节序列 **100% 相同**，Turn 2/3/4 的 `cache_read_input_tokens` 持续命中 Turn 1 前缀，Turn 4 的 `McpContextDelta` 注入为 0 字节。
5. **Resize 与 Scrollback 行为【必须验证】**：在空态与对话态连续拖拽终端宽度跨越 `120 → 79 → 59 → 39 → 100`，空态无残影、无 panic、CJK / 长路径无折行漂移；提交首条消息后上滚原生 scrollback 不含残留欢迎框线；复制对话正文不含隐藏的 MCP 诊断或状态条文本。
6. **超时 / OAuth / 重连 / 取消 / 重载 / 会话切换【必须验证】**：断网或杀掉子进程触发重连时不阻塞当前输入且旧世代回调被丢弃；401 返回后自动转 `NeedsAuth` 且不抢占焦点弹窗，执行 `/mcp auth <id>` 完成后下一 Turn 自动可用；删除配置中已用 MCP server 并 `/mcp reload` 后继续对话不触发 Provider 400 错误；切换到历史会话再切回不重复注入已注入过的 `McpContextDelta`。

---

## 6. 未确认的问题与无法从公开资料核实的部分

1. **XYlitol 本地未推送代码与 `layout/` 具体装配点**：公开仓库 `StrayDragon/xylitol` 核实至 `f0ae48e86bc7`（2026-12-19），但未展开 `crates/xylitol-app-tui/src/layout/` 所有子目录，因此 `render_loaded_resources` 的精确父容器调用位置，以及本地分支是否已有未推送的 `LoadedResourcesSnapshot` 改动，须在实施 Slice 1 前对照本地工作树确认。
2. **XYlitol 现有 `codemode` 插件与 MCP 路由关系**：仓库中存在 `plugins/xylitol-official-plugin-codemode`，但本次未逐行核实其是否已接管部分 MCP 工具执行；若已具备稳定沙箱执行路径，Slice 3 可直接复用为高阶 Gateway，仅补齐 `mcp_search_tools` / `mcp_describe_tool` 与 `McpContextDelta`。
3. **Claude Code 闭源 TUI 内部实现**：欢迎 / 空态 React 组件树、`<Static>` 挂载细节以及社区讨论的 `deferred_tools_delta` 内部消息格式未开源，仅以官方文档与公开 changelog 为准。
4. **Gemini CLI 与 OpenCode 的局部未核实点**：Gemini CLI 在调用 `setTools()` + `updateSystemInstruction()` 后的真实服务端缓存命中遥测无公开基准数据；OpenCode `packages/core/src/session/` 中调用 `awaitStartup()` 与装配 `McpInstructions.load()` 的精确行号因 API 响应截断未能拉取，但其 `mcp/` 目录下的核心协议与排序逻辑已直接核实。
