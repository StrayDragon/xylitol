# XYlitol 设计语言与符号真源（`app/DESIGN.md`）

本文件是 `app/` 展示层（TUI + Web/GUI）的唯一本地设计语言与符号体系真源。所有语义色值统一定义于 [theme.json](theme.json)，符号实现统一收口于 [icons.ts](src/ui/icons.ts)，界面流转状态机收口于 [navigation.ts](src/navigation.ts)（Dev-only XState v5 图穷举校验见 `tools/ui-state-check/`），活体标本见 [Gallery.tsx](src/ui/Gallery.tsx)，组件与页面严禁硬编码 `#hex` 或散落裸符号。

## 1. 视觉哲学（无框 Surface + 左侧 2px 语义竖条）

XYlitol 的界面哲学是**克制、高信噪比、拒绝「方框堆叠」**（零阴影、零嵌套四面边框、零复古 `[IDLE]`/`[ok]` 方括号、零虚假 IDE chrome）。层级仅靠四条规则表达：

1. **开放画布（`surface`）**：Agent 正文直接落在 1px 左侧时间轴导轨上；用户消息使用 `surface-variant`（`card`）色带，思考、工具、执行、差异、上下文压缩/交接等常规步骤使用低对比 Surface 色带区分层级。
2. **高关注语义竖条（`FacetSurface` 2px）**：错误、失败/中止、崩溃待确认、回退检查点 warning、审批门与交互卡、Composer 与队列气泡、开放式 btw 旁路槽、外部注入来源、Toast 与浮层容器、Mermaid 源码回退提示使用左侧 2px 语义竖条（TUI 用单列 `▎`，Web/GUI 用 `border-l-2`）；所有已完成且无错误的工具调用块（`status === "completed" && !isError`）使用左侧 2px 霜绿 `success` 竖条，与 `error`/`warning` 对称。思考两态、常规步骤与上下文压缩/交接展开摘要只使用低对比色带，不叠加竖条。
3. **介入态凝聚（`surface-variant` + 左侧 2px 语义竖条）**：需要人工决策或输入时（`SurfaceCard`、`DecisionCard`、`InlineBanner`、`Composer`），靠 Surface 色带分层与左侧语义竖条凝聚视线。
4. **零抖动选中与可折叠区悬停纪律**：列表项、Picker 选项、补全项与 Tab 选中态统一使用**整行高亮色带 + 前景加粗**（绝不前置 `>` 造成横向抖动，也**不在列表项左侧叠竖条**；左侧 2px 语义竖条专留给 `FacetSurface` 容器）。**任意可折叠区在指针移入时背景微微提亮**（TUI 复用 `nsh` 悬停色带，Web 用 `hover:` 轻提亮），整行支持点击或 `Enter`/`Space` 切换，箭头方向严格统一 `▸`（收起）/ `▾`（展开）。Mermaid 源码回退及同类错误/回退提示把状态标题与失败原因合并到同一行，且只显示 1 个状态图标，展开体内不再重复 `alert` 图标行。

### 用户可见文案纪律（去抽象化）
内部架构术语（`ContextEpoch` / 纪元、晶脉节点、棱面、PTC）只留存于工程文档；面向用户的界面文案一律使用直觉表述（如「上下文已压缩 / 已交接」「已完成 · 3 步 · 4.2s」「脚本执行」）。

---

## 2. 双模底色与 6 语义色相带

每个语义色相严格对齐 `nsh-platform-tui` 的 6 组终端强调色（`blue/cyan`、`green`、`magenta`、`yellow`、`red` + 中性岩灰），确保 Truecolor、256 色与 16 色终端均清晰和谐：

| 语义角色 | 浅色 · 雾冰纸面 (`light`) | 深色 · 暮蓝夜晶 (`dark`) | 终端色相映射 | 典型用途 |
| --- | --- | --- | --- | --- |
| `background` / `surface` | `#F4F2ED` | `#121821` | 终端背景 | 主画布底色 |
| `card` / `surface-variant` | `#FAF8F4` | `#202B3A` | 亮一级 Surface | 聚焦卡片、浮层背景 |
| `surface-code` / `muted` | `#EAE8E2` | `#171F2B` | 暗一级 Surface | 代码块、Diff、输入框微下沉槽 |
| `foreground` / `muted-foreground` | `#1F2B37` / `#4A5A6B` | `#ECE8E1` / `#9AA9B8` | 前景 / 淡化前景 | 正文与次要元信息 |
| `sidebar` | `#EFECE5` | `#1A2330` | 边栏 Surface | Dock 边栏与主画布分层 |
| `border` / `outline` | `#D4DCE2` | `#2E3B4E` | 细分隔线 | 1px 导轨与细分割线 |
| `primary`（晶蓝） | `#4E6E88` | `#8FB4CC` | `blue` / `cyan` | 主动作、`/` 命令、运行态 |
| `success`（霜绿） | `#2E6F56` | `#7BB59D` | `green` | 通过、`@file`、Diff 新增 |
| `skill`（紫晶） | `#6E5693` | `#B89CE0` | `magenta` | `$skill`、外部 `mcp:*`、插件槽位 |
| `warning`（羊皮琥珀） | `#855828` | `#D6A672` | `yellow` | Steer 插队、`Aborted`、待审批、`cache%` |
| `destructive`（暮玫红） | `#A64B5E` | `#DF8E9E` | `red` | 失败、阻断、Diff 删除 |

- **工具着色规则**：全部内置工具名（`read`、`glob`、`grep`、`edit`、`write`、`bash`、`run_code`、`surface`）统一用**主前景色加粗**（绝不发灰），靠状态图标与右侧元数据（`+18 -6` / `新建 42 行` / `exit N` / 耗时）区分；外部 `mcp:*` 与 `$skill` 使用紫晶 `skill` 语义色。

---

## 3. 排版、间距与动效标尺（Motion Inventory）

- **Web / GUI 字体与图标**：结构标题用 **Atkinson Hyperlegible**，正文与控件用 **Cabin**，代码 / Diff / 尾栏指标用 **Fragment Mono**（开启 `tabular-nums`）；图标统一经 `src/ui/Icon.tsx` 渲染 16×16 `1.5px` 几何 SVG（GUI/Web 严禁以文本字符充当图标）。
- **间距与圆角**：间距阶梯 `4 / 8 / 16 / 24 / 32px`；圆角默认 `4px`（`--radius: 0.25rem`）；Web/GUI 对话流 `<List>` 启用 `fadingEdgeLength={12}` 做上下 12pt 无框柔和淡出。对话流留白层级为「轮次前后留白（用户行额外顶部留白叠加条目间距）> 块内行距（`StreamBand` / `FacetSurface` 内边距与间距）> Agent 组内紧凑间距（主回复根容器间距）」；TUI 按单格网格取整，避免在竖直方向叠加无意义留白。
- **零音效与不透明主画布（V1.0 明确边界）**：静默无音效；主代码/对话画布保持不透明，确保极高对比度与可读性。

### 3.1 Motion Inventory（跨端动效清单）

动效 Token 收口于 `src/ui/motion.ts`（`instant 120ms` / `fast 180ms` / `base 240ms` / `slow 360ms`），全部运行在 NSH 原生 UI 线程（零 JS 逐帧动画）：

| 界面状态变化 | Web / GUI 动效工具与 Token | TUI / `reduceMotion()` 降级 |
| --- | --- | --- |
| 控件悬停（按钮、可折叠行） | `transition-colors duration-120 ease-out` 轻提亮 | 瞬时切悬停色带 |
| 按钮按压 | `transition-transform duration-150 active:scale-[0.97]` | 瞬时反显/深色带（`scale-100`） |
| S1 空态 → S2 对话流（首条输入） | 首条输入同帧退场（无拖泥带水延迟） | 同帧瞬切 |
| 思考流 / 工具运行中 | 状态标柔和呼吸 / 旋转指示，空闲即静默 | 静态或低频字形切换，空闲静默 |
| 折叠区展开/收起（思考两态、工具、Mermaid、压缩交接事件） | 箭头与内容区 `fast` 过渡，无弹跳 | 瞬时展开/收起 |
| Mermaid 流式输入 → 闭合 → 就绪/回退 | 前端 `lovely-mermaid`（TUI）与 `pele`（Web/GUI）本地同步双引擎，流式 token 按 100ms 节流并保留上一有效帧；流式期间最小保留高度只增不减，围栏闭合后收敛到精确高度，用户手动收起或切换源码后不被宽度重算重置 | 同帧稳定单行头与瞬时展开；TUI 文本图按列宽重算时沿用旧 ready，峰值行数只增不减，闭合后收敛精确高度 |
| 浮层与弹窗（C7a–C7e、补全浮层） | `popupStartingStyle`/`popupEndingStyle` 轻缩放（0.97→1）+ 淡入 `200ms` / 退场 `140ms` | 瞬时显隐 |
| Dock 单行头部/网格选单、上下分屏与跨栏重排 | 瞬时显隐与重排（不叠加逐帧或重排动画）；拖拽落点虚线以 `primary/40` 即时出现、松手即清除 | 瞬时；上下分隔条以 `─` 呈现并支持方向键/`Home`/`End`；无指针拖拽 |
| 瞬态通知（C8 Toast） | `ToastStack(topRight)` 滑入 `200ms` / 淡出 `140ms` | 右上角非聚焦 `<Overlay>` 瞬时显隐 |
| 高频流式 Token 与尾栏计数 | **无动效**（每帧高频变化，保持零抖动） | **无动效** |

---

## 4. 三档符号体系与零 Emoji 红线（SSOT 对齐 `src/ui/icons.ts`）

- **运行时默认策略**：TUI 默认 **Tier 1 激进 Nerd Font**（经 `nsh 0.11` 实证，下表 10 个核心 PUA 码位均为 **1 Cell**，**不在符号后固定补尾随空格**），按 `nerd → unicode → ascii` 自动降级。
- **全端零 Emoji 红线**：禁止在任何终端/Web 组件或画布中使用 Emoji（例如暂停固定用 `‖` `U+2016`，**严禁** `⏸` `U+23F8`）。
- **静态 HTML 画布约束**：在浏览器预览画布（如 `.anyfacts/`）中不裸写 PUA 码位（避免无字体方块乱码），统一呈现对应 Tier 2 Unicode 或 16×16 SVG。

### 4.1 10 核心角色符号表（Tier 1 → Tier 2 → Tier 3）

| `IconName` | 语义角色 | Tier 1 · Nerd Font (1 Cell) | Tier 2 · Safe Unicode | Tier 3 · 7-bit ASCII |
| --- | --- | --- | --- | --- |
| `brand` | 品牌 / 上下文整理 | `nf-md-hexagon_outline` (`U+F02D9`) | `⬡` | `*` |
| `check` | 工具成功 / 通过 | `nf-oct-check_circle` (`U+F49E`) | `✓` | `ok` |
| `error` | 工具失败 / 报错 | `nf-oct-x_circle` (`U+F52F`) | `✕` | `err` |
| `running` | 运行中 / 思考流 | `nf-md-loading` (`U+F0772`) | `◉` | `..` |
| `file` | `@file` 文件引用 | `nf-oct-file_code` (`U+F40D`) | `@` | `@` |
| `skill` | `$skill` 技能触发 | `nf-cod-sparkle` (`U+EC10`) | `✦` | `$` |
| `branch` | Fork 分叉 / 旁路 | `nf-oct-git_branch` (`U+F418`) | `⑂` | `fork` |
| `alert` | 审批门禁 / 警示 | `nf-md-shield_alert` (`U+F0ECC`) | `◬` | `!` |
| `mcp` | MCP 服务 / Inspect | `nf-md-power_plug` (`U+F06A5`) | `◈` | `mcp` |
| `prompt` / `agent` | 输入提示符 | `nf-cod-chevron_right` (`U+EAB6`) | `❯` | `>` |

### 4.2 高频状态与操作微符号（纯文本 Unicode，跨端统一）

| `IconName` | 语义角色 | Unicode | ASCII | 说明 |
| --- | --- | --- | --- | --- |
| `ready` / `pending` | 就绪选中 / 待执行 | `●` / `○` | `*` / `o` | 模型、队列与工具排队态 |
| `expanded` / `collapsed` | 折叠展开指示 | `▾` / `▸` | `v` / `>` | 全折叠区统一箭头 |
| `stripe` / `rule` | 左侧竖条 / 细线 | `▎` / `─` | `\|` / `-` | 无框 Surface 语义竖条 |
| `aborted` | 工具中止（超时/取消） | `⊘` | `!` | 琥珀色，区别于红叉报错 |
| `surface` | Surface 交互卡锚点 | `◇` | `<>` | 流内定位锚点 |
| `rewind` | 检查点回退 / 撤销 | `↺` | `undo` | 文件回退系统微行 |
| `swap` | 模型或配置切换 | `⇄` | `<->` | 模型切换事件行 |
| `dockLeft` / `dockLeftOpen` | 左栏关闭 / 打开 | `◧` / `◩` | `[| ]` / `[<|]` | 左栏可点击开关，选中态表示可见 |
| `dockRight` / `dockRightOpen` | 右栏关闭 / 打开 | `◨` / `◪` | `[ |]` / `[|>]` | 右栏可点击开关，选中态表示可见 |
| `promote` | Follow-up 立即插队 | `⇧` | `^` | 队列插队动作 |
| `paused` | 自动出队已暂停 | `‖` (`U+2016`) | `\|\|` | 严禁使用 `⏸` (`U+23F8`) |
| `edit` / `externalLink` | 编辑队列 / 外链跳转 | `✎` / `↗` | `edit` / `->` | 操作微标与浏览器跳转 |

Dock 左右开关在 Tier 1 使用 Nerd Font `nf-md-dock_left`（`U+F10AA`）与 `nf-md-dock_right`（`U+F10AB`）；打开与关闭共用同一字形，由按钮 `selected` 状态表达打开。Tier 2 Unicode 与 Tier 3 ASCII 保持上表的关闭/打开两态字形。Web/GUI 的 16×16 SVG 关闭态为圆角外框加分隔线（左栏 x=6.5、右栏 x=9.5），打开态在外框与分隔线基础上叠加对应侧栏的半透明填色，两态均不绘制箭头。按钮可访问名保持「切换左栏 / 切换右栏」。

---

## 5. 跨端稳定布局原则与有据例外

- **分层纪律**：Feature Views 只消费 Headless Store 与 `src/ui/`，禁止直调 `nsh/base` 交互控件或手搓按钮；`nsh` 具体版本的实证 workaround 与过期清理条件维护在项目 skill [.agents/skills/xylitol-app-nsh/SKILL.md](../.agents/skills/xylitol-app-nsh/SKILL.md)（不固化为永久文档债务）。
- **跨端交互约定**：
  - Diff 视图宽度 `>= 120` 列默认 `split`，`< 120` 列 `unified`；
  - Dock 采用 `Slot → PaneGroup → View` 三层布局，唯一真源为 Headless 状态层的纯 reducer `dockLayout`；导航状态机、Store、命令面板、快捷键与拖拽落点只产出统一的 `DockLayoutCommand`。Slot 持有 `openIntent`（用户意图）、`open`（仅由 `openIntent && canShowDocks` 派生的可见性）与 `widthRatio`；PaneGroup 持有 `views`（该栏独占的 View 列表，单一归属）、1–3 个互异且属于 `views` 的纵向 `panes` 及与分屏数等长且总和为 1 的 `paneRatios`（`primary`/`split` 仅为前两个分屏的派生别名）；View 仅引用注册表 id。默认归属左栏 `[threads, mcp, btw, files, outline, tasks, logs, diffs]`、右栏 `[inspect, surface]`。跨栏移动当前 View 时源栏保持打开并选相邻新主视图（分屏自动合并），源栏排空则关闭并清意图；目标栏插首位并激活；空栏重开按默认视图补齐，已被他栏拥有的 View 不重复接管，全部被占时保持空组并呈现空态；
  - Dock 头部为单行紧凑布局：当前 View 以胶囊呈现视图图标（TUI `≡`、GUI 三条线性 SVG）、名称与 `序号/总数`（无视图时显示无视图与 `0/0`），胶囊打开紧凑网格选单（2 列 × 2 行、每页四个 View，可翻页并显示页码，首尾页按钮禁用）；网格项直接切换当前面板视图，主面板项附带「+分屏」动作，已处于 `primary` 或 `split` 的 View 不能再次分屏；分屏/移动/关闭为带可访问名称的独立图标按钮。`Alt+V` 打开当前激活 Dock 的选单、`Alt+N` 循环切换主视图、`Alt+S` 分屏、`Alt+W` 合并、`Alt+M` 将当前视图移至对侧栏；命令 `/dock <view|split|merge|move|menu> [view]`、`/split [view]`、`/merge` 与命令面板走同一指令入口，不绑定 `Ctrl+M`；
  - 每个 Dock 栏最多支持 3 个纵向分屏（归一化比例与相邻横向分隔条）；分屏候选必须是本栏已有且非当前主视图的 View；横向分隔条可聚焦，支持指针拖拽或 `↑`/`↓` 步进、`Home`/`End` 到上下界（GUI 为 1pt 高细分隔线，hover/focus/拖拽时高亮为主色；TUI 以 `─` 字符呈现）；每个分屏/Tab 头部提供独立的 `×` 关闭动作（仅关闭该单个分屏 Tab）；每个打开的 Dock 头部包含独立的整栏折叠开关图标（`dockLeftOpen` / `dockRightOpen`），与 Footer 的 `Ctrl+B` / `Ctrl+\` 及 GUI TopTabs 开关一致；合并只保留主视图；分屏比例钳制在 `[0.2, 0.8]`，各分屏按比例分配剩余高度；
  - Dock 宽度同样只存 `widthRatio`，由视口列数纯函数解析为列数并按运行时可用空间钳制、护住主栏最小宽度；左右栏同时打开且超出可用空间时从较大者回退。Dock 内侧边框分隔条支持指针拖拽与 `←`/`→`、`Home`/`End`，hover/active/focus 有可见反馈；空间不足仅隐藏显示并完整保留 `openIntent` 与布局，宽屏恢复后自动恢复可见（窄屏命令面板打开 Dock 仍回落既有覆盖层/Inspect 入口，不渲染实体侧栏）；
  - 桌面指针拖拽与 TUI 指令共用同一套落点契约：胶囊携带 `DockDragPayload`；落入 Dock 时按头部/上半区/下半区分派 `tabStrip`/`upper`/`lower` 落点并显示虚线 Ghost 提示与插入区域，落入主舞台左右外缘 20% 带时显示舞台 Ghost 落点并自动开栏停靠；`resolveDockDropCommand` 将落点还原为同一 `MOVE_VIEW` 指令，同槽同位置不产生指令；TUI 无指针拖拽，布局动作由键盘与命令承担；
  - C5 Footer 的左右栏提示是可点击开关：Tier 1 Nerd 共用同一 Dock 字形，打开态由按钮 `selected` 与高亮表达；Tier 2/3 使用开/关两态字形；同时显示动态绑定的快捷键，激活态仅反映实际可见性，空间不足隐藏时不点亮；
  - Composer 在 Running 态锁定：`Enter = Steer`、`Shift+Enter`（Kitty/CSI-u）与 `Ctrl+J`（通用 0x0A）= 换行、`Alt+Enter` / `Ctrl+Enter` = Follow-up 排队、`mod+shift+enter` = 立即插队；`Ctrl+G` 打开内置编辑器；快捷键展示交由 `keymap.label` 自动适配 macOS 与 Linux；
  - 统一等宽输入区锚定浮层：命令面板（C7a）、`/model`（C7b）、线程与 MCP（C7c）、帮助速查（C7e）与 `/slash` / `@files` / `$skills` 补全浮层（`CompletionMenu`）统一锚定在输入区（含 Composer 顶部 1 行保留槽）正上方，与输入区严格等宽、清晰边框，浮在对话流之上且不挤压 `Transcript` 重排，绝不遮挡输入区与底栏；TUI 遵守 W8，由无填色外框承担清晰边框、内层独立填色 Surface 承担背景；Web/GUI 使用清晰边框浮动面板覆盖对话流上方，底层对话保持可辨识；补全浮层绝不抢输入焦点；全屏编辑弹窗（`Ctrl+G`）保留全屏模态形态；
  - Composer 顶部固定保留 1 行高度独立槽位（TUI `16pt` = 1 Cell，Web/GUI `20–24pt`），使对话流底行永不紧贴输入框，并为输入区上方浮层提供稳定锚点；
  - C8 通知槽分层：TUI 使用非聚焦右上角 `<Overlay>`（3 行内容 + 自动边框，`C1 TopTabs` 可见时下移 1 行；严禁使用 `ToastStack`），Web/GUI 使用 `ToastStack(topRight)`；常驻异常通知（`budget_exhausted` / `rate_limited` / `host_disconnected` / `needs_recovery` / `missing_api_key`）位于瞬态 Toast 之上，不自动超时，显示条数/标题摘要与点击动作入口（打开模型选择、立即重连、跳转 Inspect/人工裁决），对话流顶部不再占用整行 `InlineBanner`（零顶部行税）；瞬态 Toast 仍按 2.5s 自动退场；
  - 对话流中 Agent 主回复头部只显示品牌图标（TUI 品牌 glyph、Web/GUI 16×16 六边形 SVG，读屏名 `XYlitol`）与模型名/effort 合并摘要，不显示「XYlitol」文字；思考态只保留「思考中 / 已思考」两个标题，两态均可展开/收起并共用同一普通步骤背景块与折叠行结构（展开态无左侧 2px 竖条），展开后才显示推理正文；
  - 用户消息不使用「你」标签：图标与正文、插队标或外部来源文字处于同一内容行，时间戳位于首行最右且不随长文换行移位；长文本在弹性内容列内折行，时间戳顶部对齐、右边界与正文列右侧一致；附件位于正文行下方并与内容列左对齐；时间缺失时不保留占位；普通用户行统一使用 `surface-variant` 色带与一致的左右留白，外部注入来源保留 `skill` 语义竖条与来源文字；
  - Mermaid 按单次围栏扫描生成的单一有序分段原位渲染，保持正文、图、后续正文的原始顺序；未闭合或渲染中的块保持单行稳定头（`mermaid · 生成中` / `mermaid · 渲染中`），不显示示例或假图，后续未闭合围栏不影响前面已闭合图；渲染改为前端本地同步双引擎（零 IPC 往返）：TUI 调 `lovely-mermaid` 并按主栏实际可用列宽（扣除可见 Dock 宽度与留白）校验 `art.width`，Web/GUI 对未闭合围栏裁去末尾不完整行后调 `pele` 生成 SVG，并把当前 light/dark 主题的 `--pele-*` 变量内联注入根 `<svg style>` 以响应明暗切换；流式期间以 100ms 节流、保留上一有效帧、峰值行数/高度只增不减，围栏闭合后立即同步渲染并收敛到精确高度，消除抖动；用户可收起/展开并独立切换源码，源码按钮展示且复制原始源码（源码视图与块展开态分开，按稳定 `sourceHash + ordinal` 存 Store，`live→final` 复用）；终态解析失败或超宽在原位回退源码并保留 warning 竖条，回退标题与失败原因合并为单行（`mermaid · 源码回退 · 解析失败或超出可用宽度`）且只显示 1 个状态图标，展开体内不出现重复的 `alert` 图标行；宽度变化期间保留旧 ready 图，直到新结果到达或回退；
  - 上下文压缩与交接按真实事件渲染单个虚线分隔行：行内显示事件名称、明确标注的近似 token 与展开/收起摘要；展开为普通步骤背景块（无左侧 2px 竖条，沿用折叠行结构），展示结构化摘要、压缩比、API 实际 usage、原始记录提示与 Inspect 入口；活动纪元摘要由 Inspect 与事件展开承接；Inspect 诚实展示压缩策略与触发、前缀保持与指纹、Harness 工具门裁决、程序保障与摘要助手和 LLM API 的实际请求、响应及每轮 usage；
  - TUI 输入框沿用终端行编辑习惯（`Ctrl+A` / `Ctrl+E` / `Ctrl+U` 等）；Web/GUI 输入框沿用平台原生编辑、选择、复制、粘贴与撤销习惯；`Ctrl+C` 在 TUI 中先清空当前输入内容（草稿、附件、粘贴芯片），输入为空且运行中时先取消运行，再次按下由宿主退出；存在文本选区时保留复制行为；
  - Esc 分级退栈顺序为关闭浮层 → 取消运行 → S3_Inspect 返回对话，输入草稿保留；瞬态 Toast（C8）仅由超时或显式关闭退场；
  - `Composer` 首次进入对话视图时获得默认输入焦点；默认焦点位于输入框，`Tab` / `Shift+Tab` 将焦点归还输入框；按 `F6` 进入选择模式后可用 `Tab` / `Shift+Tab` 遍历交互项，再按 `F6` 回到输入框；模态浮层沿用自身焦点循环；
  - Web/GUI 对话流 `<List>` 启用 `fadingEdgeLength={12}`；TUI 保持整格对齐。
- **3 条有据例外（相对 NSH 通用指南默认项）**：
  1. **TUI 瞬态通知走右上角非聚焦 `<Overlay>`**：实证 `nsh 0.11.0` TUI `ToastStack` 会直接覆盖底栏输入行（Web/GUI 照常使用 `ToastStack(topRight)`）。
  2. **TUI 默认激进 Tier 1 Nerd Font**：面向现代开发者终端，按 `nerd → unicode → ascii` 降级，严禁单靠颜色表达状态；Web/GUI 遵守指南改用 SVG `<Icon>`。
  3. **零音效与不透明主画布**：高频编码场景保持静默、高对比度与零背景透射干扰。
