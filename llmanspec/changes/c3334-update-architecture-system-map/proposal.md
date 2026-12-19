---
depends_on: []
title: 系统分层图谱补齐 L1 域图
needs_specs_change: true
---

## Why

`architecture-system-map` 当前只有 L0 系统主体分层图；除 Agent 与 Infra 外，L0 节点直接引用少量能力场景，各主体缺少统一的 L1 域级能力索引。读者无法从系统入口逐域下钻并看到全部 capability 规格，规格之间缺少可串起的主线。

对齐 crystalith 的 system-backbone 形态后，系统入口提供 L0 主体图，每个域提供一条 L1 域图，全部 capability 规格挂在域图节点说明中，形成可下钻的树。

## What Changes

- 保留 L0 规则 r3384 的系统主体图，把各主体节点的引用改到对应 L1 域图规则。
- 在 `architecture-system-map.feature` 新增 8 条 L1 域级能力索引规则：客户端域、Host 域、Agent 域、Infra 域、Protocol 域、Config 域、CLI 域、平台装配域。每条规则含 `@flow` 与 `@nodes`，把对应 capability 规格挂到节点说明。
- 既有 `agent-core` r3382 与 `infra-core` r3388 继续作为域内细图，由对应 L1 规则的节点引用。
- 不修改产品行为、生产代码与可执行 BDD 场景。

## Non-goals

- 不重写各 capability 规格的规则细节。
- 不修改术语表；新增内容不使用未在词表或内置词表中定义的 `[[术语]]`。

## Open Questions

- 域划分与下钻粒度待人工在 Studio 确认。
