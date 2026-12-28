# `tools/ui-state-check`（单真源 XState v5 Vendor 同步与 MBT 校验）

本目录同时承担两项开发期职责：

1. **确定性 Vendor 同步与合规海关（`just app-vendor` / `--check`）**：通过 `build-vendor.ts` 从锁定的 `bun.lock` 校验 SPDX 宽松许可白名单与加固 QuickJS 禁令（零 `eval` / `new Function` / `Function(`），生成 `app/src/vendor/xstate/{index.js,index.d.ts,LICENSE.txt}`（全部带 `@generated` 禁改头与 MIT 版权声明）。
2. **模型驱动穷举测试（`just app-mbt`）**：先运行 `--check` 机械防漂移，再直接消费运行时 `app/src/navigation.ts` 导出的唯一真源 `createUiNavigationMachine()`，经 `xstate/graph` `getShortestPaths` 穷举全可达状态不变量、ESC 5 级优先级与 Viewer 只读守卫——彻底零双写。Dock 布局指令按事件族单独穷举（Overlay × 导航上下文与 Dock 布局上下文的笛卡尔积会使单图状态爆炸）：`validateDockLayout` 判定 `Slot/PaneGroup/View` 单一归属、`primary`/`split` 互异且属于本栏、`openIntent` 空间门控（`open === openIntent && canShowDocks`）与 `splitRatio` 边界；`MOVE_VIEW`、`SPLIT_PANE`、`MERGE_PANE`、`OPEN_VIEW`、落点 `placement` 与宽度/分屏比例写入后均按最短路径状态重放核对 `docksEqual`。`resolveDockDropCommand` 的落点契约由 `app/src/__tests__/dockLayout.test.ts` 覆盖。

## 运行

```sh
just app-vendor   # 升级 xstate 后重新同步 app/src/vendor/xstate/*
just app-mbt      # vendor 逐字节防漂移校验 + 运行时状态机图穷举测试
```
