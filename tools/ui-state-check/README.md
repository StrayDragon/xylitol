# `tools/ui-state-check`（单真源 XState v5 构建与 MBT 校验）

本目录同时承担两项开发期职责：

1. **确定性 Vendor 构建（`just app-vendor`）**：通过 `build-vendor.ts` 从锁定的 `bun.lock` 打包 `xstate@5.33.5` 的纯转换子集（`setup`/`createMachine`/`assign`/`initialTransition`/`transition`/`stateIn`/`and`/`not`）至 `app/src/vendor/xstate.js`，并机械检查加固 QuickJS 禁令（零 `eval` / `new Function` / `Function(`）。
2. **模型驱动穷举测试（`just app-mbt`）**：直接消费运行时 `app/src/navigation.ts` 导出的唯一真源 `createUiNavigationMachine()`，经 `xstate/graph` `getShortestPaths` 穷举全可达状态不变量、ESC 5 级优先级与 Viewer 只读守卫——彻底零双写。

## 运行

```sh
just app-vendor   # 升级 xstate 版本后重新确定性打包 app/src/vendor/xstate.js
just app-mbt      # 穷举校验运行时状态机不变量
```
