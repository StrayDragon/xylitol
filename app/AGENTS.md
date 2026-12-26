# app/ 目录 Agent 指南

`app/` 是 nsh TSX 同源应用（TUI + Web），整体属 T2 变量面，受项目硬定理 `ui-governance`（[ui-governance.yml](../llmanspec/theorems/architecture/ui-governance.yml)）约束，不写入 `llmanspec/specs/`。

## 三层边界

| 层 | 位置 | 允许职责 |
|---|---|---|
| Headless Client Core | `src/{protocol,transport,navigation,store,selectors,commands,keymap,registry}.ts` | DTO 镜像、传输、界面状态机、状态归约、纯选择器、命令目录、键位与扩展注册表 |
| UI Foundation | `src/ui/`、`theme.json`、`DESIGN.md` | 设计语言、语义 Token、符号表与语义控件，只消费 Core |
| Feature Views | `src/App.tsx`、`src/components/` | 页面组装与展示，只消费 Store Signal 与动作 |

- Headless Core 零 UI 组件、零列宽与像素假设，必须跨 TUI 与 Web 复用。
- Feature Views 禁止重做领域归约，也禁止直接调用 `HostTransport`。
- 列表行展开态等瞬态 UI 状态按稳定 id 存在 Store，禁止在可复用行内新建局部 `signal()`。

## nsh 0.11 红线

- 组件只运行一次，禁止解构 props；`<If>`/`<Each>`/`<List>` 内的响应式表达式按函数调用读取。
- 所有 `onPress`/`onSubmit`/`keymap` 回调必须显式 `try/catch` 降级；`<ErrorBoundary>` 只拦渲染期异常。
- 终端与窗口/Web 用 `platform.idiom === "terminal"` 区分，禁用 `platform.desktop`。
- 严禁绑定 `Ctrl+M` 与 `Ctrl+G`，严禁手写第二套终端事件循环或私改 raw mode，严禁使用 `<WebView>`。

## 设计语言与符号真源

- 视觉底色、6 语义色相带、三档符号表（含零 Emoji 红线与暂停符 `‖` `U+2016`）及无框 Surface 规则以 [DESIGN.md](DESIGN.md) 与 [theme.json](theme.json) 为唯一真源；改动或新增组件前必须先读 [DESIGN.md](DESIGN.md)。
- 禁止在组件中硬编码 `#hex` 色值或散落裸符号，统一通过 `src/ui/tokens.ts` 与 `src/ui/icons.ts` 读取。

## 验收

- 遵循硬定理 `ui-governance`：设计语言与符号基础沉淀在 [DESIGN.md](DESIGN.md)，色值/符号/界面流转状态机代码化收口于 `theme.json` 与 `src/`（活体画廊见 `src/ui/Gallery.tsx`，Dev-only XState 图穷举校验见 `tools/ui-state-check/`），组件视觉比选与实机截图验收沉淀在 `.anyfacts/`。
- 改动需通过 `just app-check`、`cd app && nsh build`、`just app-test`、`cd app && nsh test --target tui` 以及 `just app-mbt`（需同时兼容 macOS 与 Linux）。
