# app/ 目录 Agent 指南

`app/` 是 nsh TSX 同源应用（TUI + Web），整体属 T2 变量面，受硬定理 `layer-and-dependency-boundaries`（[layer-and-dependency-boundaries.yaml](../llmanspec/theorems/layer-and-dependency-boundaries.yaml)）约束，不写入 `llmanspec/specs/`。四槽位零重叠分工：稳定视觉哲学与红线归 `DESIGN.md` / 本文件，色值/符号/界面状态机代码化收口于 `theme.json` 与 `src/`，组件视觉比选与实机验收归 `.anyfacts/`。

## 三层边界（不变量）

| 层 | 位置 | 唯一职责 |
|---|---|---|
| Headless Client Core | `src/{protocol,transport,navigation,store,selectors,commands,keymap,registry}.ts`、`src/state/`、`src/vendor/` | DTO 镜像、传输、单真源 XState v5 纯状态机与引擎桥、状态归约、纯选择器、命令单源、键位与注册表 |
| UI Foundation | `src/ui/`、`theme.json`、`DESIGN.md` | 设计语言、语义 Token、符号/SVG 图标、动效标尺与受控 UI 控件（活体画廊见 `src/ui/Gallery.tsx`） |
| Feature Views | `src/App.tsx`、`src/components/` | 页面组装与展示，只消费 Store Signal/动作 与 `src/ui/` |

- **依赖单向**：Headless Core 零 UI 组件、零列宽与像素假设；Feature Views 禁止重做领域归约、禁止直调 `HostTransport`、禁止直接从 `nsh/base` 导入交互控件或手搓按钮。
- **状态归属**：列表行展开态等 per-item 瞬态状态按稳定 id 存 Store，禁止在可复用行内新建局部 `signal()`。
- **跨端分流**：端形态统一按 `platform.idiom === "terminal"` 区分，禁用 `platform.desktop`。
- **不可破坏红线**：严禁绑定 `Ctrl+M` 与 `Ctrl+G`，严禁私改终端 raw mode，严禁使用 `<WebView>`，严禁在组件中硬编码 `#hex` 或散落裸符号/Emoji。
- **测试隔离**：`nsh test` 独立挂载夹具统一命名为 `*Fixture.tsx` 并置于 `__tests__/`，其专属 `testID` 不得混入生产 `*_IDS`，禁用 `Harness`（与 `Agent Harness` 撞词）与 `Sandbox`（与外部沙箱撞词）。

## 信息索引（SSOT 指针）

| 主题 | 唯一真源 |
|---|---|
| 视觉语言、6 语义色相带、符号表、动效清单与有据例外 | [DESIGN.md](DESIGN.md) 与 [theme.json](theme.json) |
| 通用 NSH 框架 API 与设计规范 | skill `nsh` 与 `nsh-design-guides`、`app/.nsh/types` |
| 本仓 NSH 编码微规范与版本化实证边界（含过期清理条件） | skill `xylitol-app-nsh`（[.agents/skills/xylitol-app-nsh/SKILL.md](../.agents/skills/xylitol-app-nsh/SKILL.md)） |
| 界面流转状态机与 Dev-only 校验 | `src/navigation.ts`、`src/state/machine.ts`（`just app-vendor` 维护 `src/vendor/xstate/`）与 `tools/ui-state-check/` |
| 视觉设计稿与实机验收 | Stitch 设计画布（初稿参考）与 `.anyfacts/`（实机截图对照验收） |

## 验收门禁

改动须同时兼容 macOS 与 Linux，并通过 `just app-check`、`cd app && nsh build`、`just app-test`、`cd app && nsh test --target tui` 及 `just app-mbt`（门禁组成以 `justfile` 为 SSOT）。
