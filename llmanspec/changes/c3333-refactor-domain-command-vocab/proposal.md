---
depends_on: []
title: "领域命令词表移入稳定 SDK"
needs_specs_change: true
---

## Why

`architecture-core-boundary` r3428 已把产品线协议定为变量面，但稳定 SDK 仍经
`xylitol_protocol::Command` 依赖产品协议（`crates/xylitol-plugin-sdk/src/dispatch.rs:9`），
把一个入口适配器的命令形状钉进了 SDK。领域事件已按 `XyEvent`（SDK）+ `protocol::Event`
（wire）+ `xylitol-wire` 映射拆分，命令词表缺少同等的拆分。

## What Changes

- 领域 `Command` 移入 `xylitol-plugin-sdk`，只覆盖可由共享 dispatch 执行的会话命令；
  入口 / 传输级命令留在产品协议或 serve 的 payload 类型。
- `xylitol-protocol` 保留方法表、wire DTO 与双向映射；协议依赖 SDK，SDK 不再依赖协议。
- 更新 serve / kernel / app-tui / tests，以及 `scripts/check_crate_graph.py`、`src/AGENTS.md`
  与相关规格中指向 `protocol::Command` 的条款。
- 排期 A 线新增 A4，并链接本 change 的调研。

## Non-goals

- 不改 JSON-RPC 方法名、载荷字段、缺省值或错误语义。
- 不迁移 `ProductSlashCommand`、`protocol::Event`、wire `TodoList` 等相邻词表。
- 本提案先交付调研与排期条目；审核已通过，但本轮不实现代码与规格。

## Research

- [领域命令词表剥离调研](research/domain-command-vocabulary.md)

## Further Notes

调研结论：领域 `Command` 放 `xylitol-plugin-sdk`，协议保留方法表与 wire DTO，
经 `protocol → sdk` 映射；SDK 去掉对协议的依赖。入口 / 传输级变体不进入领域词表。
完整证据、方案对比、规格同步清单与验证计划见
`research/domain-command-vocabulary.md`。

## Confirmed Decisions

审核结论（2026-12-20）：

1. 领域词表落 `xylitol-plugin-sdk`。
2. 映射由 `xylitol-protocol` 承担，新增 `protocol → sdk` 依赖边；SDK 不再依赖协议。
3. 同步拆出入口级与传输级变体，领域词表只保留共享 dispatch 执行的会话命令。
4. `ProductSlashCommand` 与 wire Todo / SessionTree DTO 另立 change，不在本项合并处理。

实现尚未开始；按本次审核要求，先记录决策，不落地代码与规格。
