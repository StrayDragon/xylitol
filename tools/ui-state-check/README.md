# XYlitol UI 状态机 Dev-Only 校验（XState v5 MBT）

本目录独立于 `app/` 运行时打包范围，用于在开发期以 **0 字节运行时税**对 [app/src/navigation.ts](../../app/src/navigation.ts) 执行形式化图遍历校验（Model-Based Testing）：

- `ui-ux.machine.ts`：标准 XState v5 规范状态机（可直接粘贴进 Stately Visualizer 可视化审阅）。
- `navigation.mbt.test.ts`：利用 `xstate/graph` 的 `getShortestPaths` 穷举所有可达 `(screen, overlay, toast)` 状态与关键守卫（`Viewer` 只读、窄屏收起 Dock、分级 `ESC`），逐条重放到真实的零依赖运行时 `app/src/navigation.ts` 断言 100% 等价。

## 运行方式（macOS / Linux 通用）

```bash
cd tools/ui-state-check && bun install && bun test
# 或在仓库根目录运行：
just app-mbt
```
