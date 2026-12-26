# XYlitol UI 设计真源（`app/DESIGN.md`）

本文件是 `app/` 展示层的唯一本地设计约定，所有色值统一定义在 [theme.json](theme.json)，页面组件严禁硬编码 `#hex`。

## 1. 视觉原则（无框 Surface + 6 语义色相带）
- **双模底色**：浅色为雾冰纸面（`#F4F2ED` / `#FAF8F4` / `#EAE8E2`），深色为暮蓝夜晶（`#131820` / `#1F2835` / `#171E28`）。
- **6 语义色相带（与终端 6 色相严格对齐）**：
  - `primary`（晶蓝）：主动作、`/` 命令；
  - `success`（霜绿）：成功、`@file`、Diff 新增；
  - `skill`（紫晶）：`$skill`、扩展槽位；
  - `warning`（羊皮琥珀）：Steer、审批待决、缓存命中率 `cache%`；
  - `danger` / `destructive`（暮玫红）：失败、中止、Diff 删除；
  - `neutral`（岩灰）：正文与次要元信息。
- **拒绝四面方框与复古括号**：不叠四面 `border` 方框，不用 `[ok]`/`[IDLE]` 括号标签，不靠前置 `>` 造成选中行横向抖动；改用无框 Surface 色带（`bg-card` / `bg-surface-code`）+ 左侧 2px 语义竖条（TUI 用 `▎`，Web 用 `border-l-2`）。
- **工具着色与直觉文案**：全部内置工具名统一用主前景色加粗（不发灰），靠状态图标与右侧元数据（`+N -M` / `新建 N 行` / `exit N` / 耗时）区分类型；外部 `mcp:*` 与 `$skill` 用 `skill` 紫晶语义色。面向用户的界面文案严禁暴露内部或抽象词（如「纪元」「晶脉节点」「PTC」），一律使用直观表述（如「上下文已压缩/已交接」「已完成 · 3 步 · 4.2s」「脚本执行」）。
- **可折叠区交互纪律**：鼠标移至任意可折叠行/标题头时背景微微提亮（TUI 利用 `nsh` 悬停色带，Web 用 `hover:` 提亮 + 指针态），整行支持点击或 `Enter`/`Space` 折叠展开，`▸`/`▾` 箭头方向明确一致。

## 2. 符号表与图标层级
- 默认 **Tier 1（激进 Nerd Font）**；实证 10 个核心 PUA 码位在 `nsh 0.11` 均为 1 Cell，**不在符号后固定补空格**。
- 回退顺序：`nerd` → `unicode`（`⬡ ✓ ✕ ◉ @ ✦ ⑂ ◬ ◈ ❯ ▸ ▾ ▎ ─`）→ `ascii`（7-bit 纯文本，用于 `NO_COLOR`/极简终端）。
- **高频微符号与零 Emoji 红线**：全端禁止 Emoji；暂停固定用 `‖`（`U+2016`，禁 `⏸` `U+23F8`），高频操作统一用 `● / ○ / ◇ / ⊘ / ↺ / ⇄ / ⇧ / ‖ / ✎ / ↗`；静态 HTML 设计画布（Stitch / `.anyfacts/`）不裸写 PUA 码位，展示对应 Unicode / SVG 并标注 PUA 码位。

## 3. `nsh 0.11` 组件与布局硬约束
- **分层纪律**：Feature Views 只消费 `src/store.ts` 与 `src/ui/`，不直接手搓 `<View role="button">`，不解构 props，所有回调经 `safeHandler` 包装。
- **端形态判断**：统一用 `platform.idiom === "terminal"` 区分终端与窗口/Web，禁用 `platform.desktop`。
- **实证硬规则**：
  - `<DiffView>` 强制 `indicators="classic"`（TUI 下 `bars` 不可见），`>= 120` 列用 `split`，`< 120` 列用 `unified`。
  - `<Editor>` 与 `<Tree>` 必须显式给 `flex-1` 或 `height`；TUI `<Editor>` 无 gutter 折叠箭头，须在顶条给出 `Ctrl+Shift+[ / ]` 提示。
  - 模态面使用 `<Dialog>`（无 `<Modal>`）；`<Image>` 缩略图统一 `32×32pt`（`≤ 20pt` 会被 TUI 省略）。
  - TUI 瞬态通知走右上角非聚焦 `<Overlay>`（占 3 行，顶栏展开时下移 1 行避让），禁止在 TUI 用 `ToastStack`（会覆盖底栏输入行）。
  - Composer 在 Running 态锁定：`Enter = Steer`（`submitBehavior="submit"`）、`Shift+Enter` / `Ctrl+J = 换行`、`Alt+Enter` / `Ctrl+Enter = Follow-up`（`keymap.bind(..., { when: "always" })`）。
