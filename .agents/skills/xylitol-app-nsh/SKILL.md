---
name: xylitol-app-nsh
description: >-
  XYlitol `app/` 与 `xylitol-cli` 界面挂载层的 NSH 实战补充规范与版本化实证边界（适用 `nsh 0.11.0`，升级 `nsh >= 0.12` 时须复验清理）。改动 `app/` TSX 组件、Store、样式、快捷键、测试或 `crates/xylitol-cli` 的 `nsh-*` 挂载代码前必须阅读。
---

# XYlitol NSH 实战补充规范（版本化）

> **适用版本与过期条件**
> - `applies_to`: `nsh 0.11.0`（`nsh-platform-tui 0.11.0` / `nsh-tui-host 0.11.0`）
> - `review_when`: 升级 `nsh >= 0.12` 或调整 `crates/xylitol-cli/Cargo.toml` 中 `nsh-*` 依赖版本时，**必须逐条复验第 2 节实证边界**；上游已修复的 workaround 立即移除，不留历史包袱。

本 skill 只补充 XYlitol 结合 `nsh` 官方指南与本地探针沉淀出的实战约束；通用框架文档仍以 `nsh` 与 `nsh-design-guides` skill 及 `app/.nsh/types` 为真源。

---

## 1. 稳定编码与交互微规范（长期有效）

1. **`src/ui/` 唯一控件出口**
   - Feature Views（`app/src/App.tsx`、`app/src/components/`）只组合 `src/ui/` 与布局原语（`View`/`Text`/`Scroll`/`List`），**禁止直接从 `nsh/base` 导入交互控件**（`Button`/`Input`/`Dialog`/`Tabs`/`Select`/`Menu`/`Popover` 等），也禁止用 `<View role="button">` 手搓按钮。
   - 样式定制通过 `src/ui/` 的 `variant`/`size`/状态 props 扩展，不在业务视图里覆盖颜色、圆角、字号或内边距。
2. **跨端图标纪律（`<Icon>` 单出口）**
   - TUI 走 `src/ui/icons.ts` 三档字形（Tier 1 Nerd Font → Tier 2 Safe Unicode → Tier 3 ASCII）；
   - **Web / GUI 端严禁把文本字符（`▸` `▾` `✓` `✕` 等）或 Emoji 当图标**，统一经 `src/ui/Icon.tsx` 渲染 16×16 `1.5px` 几何 SVG + 语义 Token 着色。
3. **响应式写入与无撕裂约束**
   - 维护同一不变量的多次 `signal.set()`（如 `applyFact`、`hydrateAttach`、状态机联动）必须包进 `batch(() => { ... })`，降低 QuickJS 解释器重算开销并避免中间态撕裂。
   - `<List>` 多形态行必须在行回调内用 `const kind = computed(() => item().kind)` 分流，避免回收 cell 时重复重建无关子树；展开态等 per-item 状态按稳定 domain `id` 存 Store，禁止在行内新建 `signal()`。
   - 所有 `onPress`/`onSubmit`/`keymap` 回调经 `safeHandler` / `safeAsyncHandler` 包裹，防止回调抛错杀主 TUI 进程（`<ErrorBoundary>` 仅拦渲染期异常）。
4. **原生桌面/Web 交互手感纪律**
   - **`selectable` / `select-text` 最小作用域**：`<View selectable>` / `<TextView selectable>` 或 `<Text class="select-text">` 仅用于可复制正文、代码块、日志与值，绝不加在整个页面或 `<List>`；控件内嵌标签、时间戳、徽章用 `select-none`，防止按钮/元数据误显 I-beam 光标。
   - **`cursor` 克制**：按钮、Tab、菜单项、可折叠行不设 `cursor-pointer`；仅真正跳出应用的外部链接 `<Link>` 使用手型指针。
   - **Web / GUI 无框滚边**：对话流 `<List>` 在 Web/GUI 启用 `fadingEdgeLength={12}`（顶部与底栏接缝 12pt 柔和淡出，禁用 `maskImage`；TUI 忽略）。
   - **Prop 提前决策**：`closeOnEscape`、`closeOnBackdropPress`、`disabled` 一律走响应式 prop，不在回调里返回 boolean。
   - **API 词表与前向兼容**：组件 props 禁用 `is*` 前缀（用 `open`/`disabled`/`selected`/`readonly`）；只读布尔 reader 用 `is<Adjective>`/`has<Noun>`，禁止新增 `can*`；所有针对 `platform.os` / `platform.idiom` 等枚举的 `switch` 必带 `default:` 分支。
   - **命令策略单源**：同一逻辑命令的 `label` / `shortcut` / `disabled` / `run()` 在 `app/src/commands.ts` 统一定义，供按钮、命令面板、快捷键与未来桌面应用菜单复用。
5. **验收测试与 Finishing Checklist 纪律**
   - 交互测试优先用 `role:button[...]` / `label:...` 选择器（同步验证无障碍名称），仅在无自然语义名时退回 `testID`。
   - **就近强类型 `testID` 常量**：组件或子目录同级导出 `*_IDS = { ... } as const`（动态条目用模板函数，禁用 TS `enum` 与全局大一统常量表），测试统一经 `src/ui/testIds.ts` 的 `byId(...)` 消费，禁止新增裸串 `testID="..."` / `"id:..."`。
   - **测试夹具统一 `*Fixture.tsx` 并隔离**：`nsh test` 独立挂载夹具统一命名为 `*Fixture.tsx` 并置于 `__tests__/`，其专属 `testID` 收纳于夹具自身的 `*_FIXTURE_IDS`，不得混入生产 `*_IDS`；禁用 `Harness`（与 `Agent Harness` 撞词）与 `Sandbox`（与外部沙箱撞词）。
   - 每个新增 Overlay / Picker / Menu / Tabs 必须测试完整闭环：点击/快捷键打开 → 键盘或点选选项 → 断言结果 → `Esc` 关闭 → 焦点归还。
   - 变更必须同时跑过 `nsh check`（类型）与 `nsh build`（捕捉 `<View>裸文本</View>`、未知 Tailwind 类、缺失 capability 等）以及 `nsh test --target tui`。

---

## 2. `nsh 0.11.0` 实证边界与有据例外（升级 `nsh >= 0.12` 时逐条复验）

> 每条均经 `/tmp/tui09probe` 实机 `cells.json` 与源码核验；若未来 `nsh` 上游修复，删去对应 workaround 与本节条目。

| 编号 | 组件 / 能力 | `nsh 0.11.0` 实证行为 | XYlitol 现行策略 | 过期复验条件 |
| --- | --- | --- | --- | --- |
| **W1** | TUI `ToastStack` & `<Overlay>` | `ToastStack` 固定占底行并覆盖输入框；`<Overlay>` 忽略 `top` 样式且自动套 1-Cell 圆角框导致 `right: 0` 裁切右边框 | **有据例外**：TUI 改用右上角非聚焦 `<Overlay style={{ position: "fixed", right: 8 }}>`（顶栏展开时靠内部 1 行占位 View 下移避让）；Web/GUI 照常使用 `ToastStack(topRight)` | 升级后实测 TUI `ToastStack` 支持右上角且 `<Overlay>` 尊重 `top`/不裁切右框时移除 |
| **W2** | `<DiffView>` `indicators` | `indicators="bars"` 仅 3px，TUI 8px Cell 下完全不可见 | 强制 `indicators="classic"`（输出 `+`/`−`）；宽度 `>= 120` 列默认 `split`，`< 120` 列 `unified` | 上游为 TUI 实现 `bars` 字符回退后可复评 |
| **W3** | `<Input>` 聚焦键位拦截 | TUI 输入框聚焦时 `onKeyDown`/`captureKeys` 收不到事件，`keymap.onAction` 无法拦 Enter 系；传统非 Kitty 终端不区分 `Shift+Enter`/`Ctrl+Enter` 与 `Enter` | `Enter` 走 `submitBehavior="submit"`；自定义编辑键走 `keymap.bind(key, fn, { when: "always" })`；换行同时支持 `Shift+Enter`（Kitty）与 `Ctrl+J`（0x0A 通用） | 上游开放输入聚焦 `onKeyDown` 传递后复评 |
| **W4** | `<Editor>` & `<Tree>` | 无显式 `height`/`flex-1` 时不占行；TUI `<Editor>` 无 gutter 折叠箭头；`<Tree>` 无内置 `filter` prop | 强制给 `flex-1` 或 `height`；`<Editor>` 顶条提示 `Ctrl+Shift+[ / ]`；`<Tree>` 由应用侧过滤重建 `items` | 上游新增默认自适应高度 / gutter 折叠 / `filter` prop 后复评 |
| **W5** | `<Image>` & 模态面 | `<= 20pt` 的 `<Image>` 在 TUI 被整体省略；`nsh 0.11.0` 导出 `<Dialog>` 而非 `<Modal>` | 缩略图固定 `32×32pt`，灯箱尺寸须 `> 20pt`；模态面统一用 `<Dialog>` | 上游调整图标省略阈值或导出名后复评 |
| **W6** | 终端形态 & PUA 测宽 | 终端中 `platform.desktop === true`；10 个核心 Nerd Font PUA 码位在 `nsh 0.11.0` 均测为 1 Cell | 一律用 `platform.idiom === "terminal"` 判定终端（禁用 `platform.desktop`）；Tier 1 PUA 符号后不补尾随空格 | 换版本或改字体测宽表时重跑 10 码位单测 |
| **W7** | QuickJS 沙盒与纯 JS 库准入 | `nsh check`/`build` 不解析 `node_modules` 裸导入；hardened 模式禁 `eval`/`new Function` | **优先使用 `nsh` 与 `nsh/base` 原生能力**；若高质量纯 JS 逻辑库（零 DOM、零 `eval`/`Function`、SPDX 宽松许可）经 `nsh test --target tui` 加固实测通过，允许由 `just app-vendor` 确定性同步至 `app/src/vendor/<pkg>/{index.js,index.d.ts,LICENSE.txt}`（带 `@generated` 禁改头并受 `--check` 防漂移门禁守护；现行登记：`xstate@5.33.5` 纯转换子集） | NSH 支持原生 npm 解析时移除 `app/src/vendor/` 改为直接导入 |
| **W8** | TUI 边框/填色互斥与垂直间距 | `terminal_layout.rs` 单节点同时含 `bg-*` 与 `border-*` 时剥离边框；列向 `gap`/`margin < 16pt` 取整为 0 行 | `FacetSurface` 与 `DockContainer` 在 TUI 拆为「无填色外框承担竖条/分割线 + 内层独立填色 Surface」；TUI 区块间距用 `gap-4`/`pb-4`（16pt）保证 1 行呼吸感 | 上游允许 TUI 同节点共存边框与背景或调整间距取整后复评 |
| **W9** | TUI 饱和按钮 `stands_out()` | `nsh-platform-tui` 对高饱和 `bg-primary`/`bg-destructive` 按钮把前景文字染为同色相强调色（蓝底蓝字） | `src/ui/Button.tsx` 在 `platform.idiom === "terminal"` 下改用低饱和色带（`bg-primary/20`、`bg-destructive/20`）+ 高对比前景/语义文字 | 上游修复 `stands_out()` 对比度策略后移除终端分支 |
