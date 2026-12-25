# app/ 目录 Agent 指南

`app/` 是 nsh TSX 同源应用（TUI + Web），整体属 T2 变量面，不写入 `llmanspec/specs/`。

## 三层边界

| 层 | 位置 | 允许职责 |
|---|---|---|
| Headless Client Core | `src/{protocol,transport,store,selectors,commands,keymap,registry}.ts` | DTO 镜像、传输、状态归约、纯选择器、命令目录、键位与扩展注册表 |
| UI Foundation | `src/ui/` | 设计 Token、语义控件与主题，只消费 Core |
| Feature Views | `src/App.tsx`、`src/components/` | 页面组装与展示，只消费 Store Signal 与动作 |

- Headless Core 零 UI 组件、零列宽与像素假设，必须跨 TUI 与 Web 复用。
- Feature Views 禁止重做领域归约，也禁止直接调用 `HostTransport`。
- 列表行展开态等瞬态 UI 状态按稳定 id 存在 Store，禁止在可复用行内新建局部 `signal()`。

## nsh 0.11 红线

- 组件只运行一次，禁止解构 props；`<If>`/`<Each>`/`<List>` 内的响应式表达式按函数调用读取。
- 所有 `onPress`/`onSubmit`/`keymap` 回调必须显式 `try/catch` 降级；`<ErrorBoundary>` 只拦渲染期异常。
- 终端与窗口/Web 用 `platform.idiom === "terminal"` 区分，禁用 `platform.desktop`。
- 严禁绑定 `Ctrl+M` 与 `Ctrl+G`，严禁手写第二套终端事件循环或私改 raw mode，严禁使用 `<WebView>`。

## 验收

- 设计决策与 UI 验收证据统一沉淀在 `.anyfacts/`，不从 `llmanspec/specs/` 取真源。
- 改动需通过 `just app-check`、`just app-test`，以及 `cd app && nsh test --target tui`。
