---
depends_on: []
title: 重载模型注册表竞态修复
needs_specs_change: false
branch: sdd/c3367-fix-reload-model-registry-race
base_branch: main
base_sha: db8753b04b0a602d2e9592dd011caebb36764291
---

## Why

`XyInProcessDriver::reload_runtime` 在 `clear_tool_freeze().await` 返回后立即执行重载参与者（skills / context / models）。
actor 的回复是在 `dispatch` 内部发出的，而同一轮命令的尾段（`refresh_snapshot`、写共享快照、`slot.put` 归还 runtime）在回复之后才执行。
于是调用方恢复执行时 runtime 可能既不在 `slot` 也不在 driver 手上（还在 actor 的 `active` 里），
`ModelsParticipant` 的 `replace_model_registry` 走到 `set_pending_model_registry` 回退路径，
`available_models()` 读到的仍是旧快照。

CI 上 `xylitol-kernel` 的 `boot::tests::reload_rebuilds_model_registry_from_config` 因此偶发失败（`left: 1`、`right: 2`，0.05s 内失败），
与 `llmanspec/specs/runtime-model-registry/runtime-model-registry.feature`「`/reload` 必须 重建模型注册表」的规格不一致。

## What Changes

- actor 新增 `Settle` 命令：在 `run_actor` 取走 runtime 之前应答，语义是「上一轮命令的尾段已完成、runtime 已归还 `slot`」。
- `reload_runtime` 在 `clear_tool_freeze` 之后调用 `settle`，让参与者面对已落定的 runtime，`replace_model_registry` 直接生效而非落 pending。
- 规格不变（`needs_specs_change: false`）：本 change 只让实现符合既有规格陈述，不新增产品行为。
