---
depends_on: []
title: TUI 用户侧呈现与交互的阶段性修复
needs_specs_change: true
---

## Why

TUI 仍有较多用户侧问题，值得按同类要素汇总、分批讨论修复。本次以 2026-12-10 的一次实测为切入点：
provider 端点流式中途解码失败后，界面呈现为「半截回答 + 错误提示在消息块上方」，看起来像 TUI 卡住；
实测输入框仍可编辑、turn 已结束，问题出在呈现与状态反馈，而不是进程卡死。

本 change 只沉淀问题清单与讨论项，不锁定具体实现；后续按阶段拆分实施。

## What Changes（讨论项，未定稿）

按要素分组，具体条目待讨论补充：

1. **错误与收尾呈现**
   - `XyEvent::Error` 的 notice 位置（现在渲染在 assistant 消息块上方，观感像流仍在继续）。
   - 「本轮因错误结束」的显式状态与重试入口。
   - 错误文案的可读性（provider 原文与用户可理解摘要）。
2. **异常消息投影**
   - 流中断时截断的 assistant 消息是否持久化、是否进入下一轮上下文。
   - 与既有 error/aborted 投影规则的对齐。
3. **流中断与重试**
   - 结构化错误字段缺失时的重试分类（`Transport error` / `decoding response body` 当前不可重试）。
   - 中途重试的重复输出处理（丢弃已发 delta / 重放 / 不重试）。
4. **输入与忙碌态反馈**
   - 提交、排队、中断的可见反馈是否清晰；忙碌态与空闲态的区分。
5. **其他同类问题**
   - 待人类补充的具体条目（布局、快捷键、状态行、滚动等）。

## Non-goals

- 不修复 provider 端点本身（本机代理，不在本仓）。
- 不在本 change 内一次修完所有 TUI 问题；按阶段拆分，先讨论后实现。
- 未对齐规格前不改行为合约。

## Open Questions

- 先做哪一组要素？错误/收尾呈现是否优先？
- 截断消息：持久化但标记 error，还是完全不落盘？
- 中途重试的重复输出如何处理？
- 是否需要统一的「异常结束」状态组件，供各端复用？
- 本批次拆成几个阶段、每阶段的范围边界？

## 触发证据

- `~/.xylitol/logs/xylitol.log`：`07:31:40.569 WARN xylitol::react - model.stream failed …`
- `~/.xylitol/logs/provider-trace.jsonl`：`agent.turn phase=end`，`turn_id=890981b1-…`
- `~/.xylitol/sessions/207010ac-…/log/000001.jsonl`：截断 assistant 消息时间戳与错误同刻。
- `crates/xylitol-runtime/src/agent/runtime/retry.rs:12`：`RETRYABLE_RE` 不含 `Transport error` / `decoding response body`。
