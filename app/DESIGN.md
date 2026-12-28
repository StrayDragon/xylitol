# XYlitol 设计语言与符号真源（`app/DESIGN.md`）

本文件是 `app/` 展示层（TUI + Web/GUI）的唯一本地设计语言与符号体系真源。所有语义色值统一定义于 [theme.json](theme.json)，符号实现统一收口于 [icons.ts](src/ui/icons.ts)，界面流转状态机收口于 [navigation.ts](src/navigation.ts)（Dev-only XState v5 图穷举校验见 `tools/ui-state-check/`），活体标本见 [Gallery.tsx](src/ui/Gallery.tsx)，组件与页面严禁硬编码 `#hex` 或散落裸符号。

## 1. 视觉哲学（无框 Surface + 左侧 2px 语义竖条）

XYlitol 的界面哲学是**克制、高信噪比、拒绝「方框堆叠」**（零阴影、零嵌套四面边框、零复古 `[IDLE]`/`[ok]` 方括号、零虚假 IDE chrome）。层级仅靠四条规则表达：

1. **开放画布（`surface`）**：正文、思考流与折叠工具行直接落在 1px 左侧时间轴导轨上。
2. **微下沉槽位（`surface-code` + 左侧 2px 语义竖条）**：`<DiffView>`、代码块、Mermaid 图表与补全浮层采用轻色带对比 + 左侧竖条（TUI 用单列 `▎`，Web/GUI 用 `border-l-2`）。
3. **介入态凝聚（`surface-variant` + 左侧 2px 语义竖条）**：需要人工决策或输入时（`SurfaceCard`、`DecisionCard`、`InlineBanner`、`Composer`），靠 Surface 色带分层与左侧语义竖条凝聚视线。
4. **零抖动选中与可折叠区悬停纪律**：列表项、Picker 选项、补全项与 Tab 选中态统一使用**整行高亮色带 + 前景加粗**（绝不前置 `>` 造成横向抖动，也**不在列表项左侧叠竖条**；左侧 2px 语义竖条专留给 `FacetSurface` 容器）。**任意可折叠区在指针移入时背景微微提亮**（TUI 复用 `nsh` 悬停色带，Web 用 `hover:` 轻提亮），整行支持点击或 `Enter`/`Space` 切换，箭头方向严格统一 `▸`（收起）/ `▾`（展开）。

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
- **间距与圆角**：间距阶梯 `4 / 8 / 16 / 24 / 32px`；圆角默认 `4px`（`--radius: 0.25rem`）；Web/GUI 对话流 `<List>` 启用 `fadingEdgeLength={12}` 做上下 12pt 无框柔和淡出。
- **零音效与不透明主画布（V1.0 明确边界）**：静默无音效；主代码/对话画布保持不透明，确保极高对比度与可读性。

### 3.1 Motion Inventory（跨端动效清单）

动效 Token 收口于 `src/ui/motion.ts`（`instant 120ms` / `fast 180ms` / `base 240ms` / `slow 360ms`），全部运行在 NSH 原生 UI 线程（零 JS 逐帧动画）：

| 界面状态变化 | Web / GUI 动效工具与 Token | TUI / `reduceMotion()` 降级 |
| --- | --- | --- |
| 控件悬停（按钮、可折叠行） | `transition-colors duration-120 ease-out` 轻提亮 | 瞬时切悬停色带 |
| 按钮按压 | `transition-transform duration-150 active:scale-[0.97]` | 瞬时反显/深色带（`scale-100`） |
| S1 空态 → S2 对话流（首条输入） | 首条输入同帧退场（无拖泥带水延迟） | 同帧瞬切 |
| 思考流 / 工具运行中 | 状态标柔和呼吸 / 旋转指示，空闲即静默 | 静态或低频字形切换，空闲静默 |
| 折叠区展开/收起（工具/上下文摘要） | 箭头与内容区 `fast` 过渡，无弹跳 | 瞬时展开/收起 |
| 浮层与弹窗（C7a–C7e、补全浮层） | `popupStartingStyle`/`popupEndingStyle` 轻缩放（0.97→1）+ 淡入 `200ms` / 退场 `140ms` | 瞬时显隐 |
| Dock 边栏展开/收起（C6a/C6b） | 仅在用户主动切换时触发一次 `LayoutAnimation`（`base`） | 瞬时重排 |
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
| `error` | 工具失败 / 报错 | `nf-oct-x_circle` (`U+F49F`) | `✕` | `err` |
| `running` | 运行中 / 思考流 | `nf-md-loading` (`U+F0772`) | `◉` | `..` |
| `file` | `@file` 文件引用 | `nf-oct-file_code` (`U+F40D`) | `@` | `@` |
| `skill` | `$skill` 技能触发 | `nf-cod-sparkle` (`U+EB99`) | `✦` | `$` |
| `branch` | Fork 分叉 / 旁路 | `nf-oct-git_branch` (`U+F418`) | `⑂` | `fork` |
| `alert` | 审批门禁 / 警示 | `nf-md-shield_alert` (`U+F0483`) | `◬` | `!` |
| `mcp` | MCP 服务 / Inspect | `nf-md-power_plug` (`U+F06A5`) | `◈` | `mcp` |
| `prompt` / `agent` | 输入提示符 | `nf-cod-chevron_right` (`U+EB70`) | `❯` | `>` |

### 4.2 高频状态与操作微符号（纯文本 Unicode，跨端统一）

| `IconName` | 语义角色 | Unicode | ASCII | 说明 |
| --- | --- | --- | --- | --- |
| `ready` / `pending` | 就绪选中 / 待执行 | `●` / `○` | `*` / `o` | 模型、队列与工具排队态 |
| `expanded` / `collapsed` | 折叠展开指示 | `▾` / `▸` | `v` / `>` | 全折叠区统一箭头 |
| `stripe` / `rule` | 左侧竖条 / 细线 | `▎` / `─` | `\|` / `-` | 无框 Surface 语义竖条 |
| `aborted` | 工具中止（超时/取消） | `⊘` | `!` | 琥珀色，区别于红叉报错 |
| `surface` | Surface 交互卡锚点 | `◇` | `<>` | 流内定位锚点 |
| `rewind` | 检查点回退 / 撤销 | `↺` | `undo` | 文件回退系统微行 |
| `swap` | Dock 左右槽换挂 | `⇄` | `<->` | 可换挂边栏切换 |
| `promote` | Follow-up 立即插队 | `⇧` | `^` | 队列插队动作 |
| `paused` | 自动出队已暂停 | `‖` (`U+2016`) | `\|\|` | 严禁使用 `⏸` (`U+23F8`) |
| `edit` / `externalLink` | 编辑队列 / 外链跳转 | `✎` / `↗` | `edit` / `->` | 操作微标与浏览器跳转 |

---

## 5. 跨端稳定布局原则与有据例外

- **分层纪律**：Feature Views 只消费 Headless Store 与 `src/ui/`，禁止直调 `nsh/base` 交互控件或手搓按钮；`nsh` 具体版本的实证 workaround 与过期清理条件维护在项目 skill [.agents/skills/xylitol-app-nsh/SKILL.md](../.agents/skills/xylitol-app-nsh/SKILL.md)（不固化为永久文档债务）。
- **跨端交互约定**：
  - Diff 视图宽度 `>= 120` 列默认 `split`，`< 120` 列 `unified`；
  - 3 栏 Dock 仅在可用宽度 `>= 86` 列时同时展开，窄屏自动折叠护住对话流主栏最小宽度；
  - Composer 在 Running 态锁定：`Enter = Steer`、`Shift+Enter`（Kitty/CSI-u）与 `Ctrl+J`（通用 0x0A）= 换行、`Alt+Enter` / `Ctrl+Enter` = Follow-up 排队、`mod+shift+enter` = 立即插队；`Ctrl+G` 打开内置编辑器；快捷键展示交由 `keymap.label` 自动适配 macOS 与 Linux；
  - TUI 输入框沿用终端行编辑习惯（`Ctrl+A` / `Ctrl+E` / `Ctrl+U` 等）；Web/GUI 输入框沿用平台原生编辑、选择、复制、粘贴与撤销习惯；`Ctrl+C` 在 TUI 中先清空当前输入内容（草稿、附件、粘贴芯片），输入为空且运行中时先取消运行，再次按下由宿主退出；存在文本选区时保留复制行为；
  - Esc 分级退栈顺序为关闭浮层 → 取消运行 → S3_Inspect 返回对话，输入草稿保留；瞬态 Toast（C8）仅由超时或显式关闭退场；
  - Web/GUI 对话流 `<List>` 启用 `fadingEdgeLength={12}`；TUI 保持整格对齐。
- **3 条有据例外（相对 NSH 通用指南默认项）**：
  1. **TUI 瞬态通知走右上角非聚焦 `<Overlay>`**：实证 `nsh 0.11.0` TUI `ToastStack` 会直接覆盖底栏输入行（Web/GUI 照常使用 `ToastStack(topRight)`）。
  2. **TUI 默认激进 Tier 1 Nerd Font**：面向现代开发者终端，按 `nerd → unicode → ascii` 降级，严禁单靠颜色表达状态；Web/GUI 遵守指南改用 SVG `<Icon>`。
  3. **零音效与不透明主画布**：高频编码场景保持静默、高对比度与零背景透射干扰。
