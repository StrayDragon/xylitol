---
depends_on: []
title: 流式中断的用户侧呈现与截断消息投影
needs_specs_change: true
---

## Why

2026-12-10 本地 TUI 实测：provider 端点 `tufa:8731` 的流式响应中途解码失败
（`provider error: OpenAI Responses: stream failed: EventStream error: Transport error: error decoding response body`），
turn 以错误收尾并持久化了截断的 assistant 消息。界面呈现为「半截回答 + 错误提示在消息块上方」，
看起来像 TUI 卡住；实测输入框仍可编辑，turn 已在 15:31:40 结束（`agent.turn phase=end`，host `inflight=false`）。

上游故障不在本仓修复范围，但用户侧呈现有三处值得讨论：

1. **错误提示位置**：`XyEvent::Error` 的 notice 渲染在 assistant 消息块上方，视觉上像流仍在继续。
2. **截断消息投影**：流中断时把已收到的部分文本作为普通 assistant 消息持久化，下一轮上下文会带上半截回答。
3. **流中断不重试**：`retry-classification-structured` 规定结构化字段缺失时回落消息匹配；
   `stream failed … Transport error: error decoding response body` 不匹配 `RETRYABLE_RE`，因此不重试、turn 直接失败。

## What Changes（讨论项，未定稿）

- **TUI 收尾呈现**：error notice 移到消息块末尾或输入框上方，并给出明确的「本轮因错误结束」状态；
  避免与「流仍在继续」的观感混淆。
- **截断消息投影**：把流中断的 assistant 消息标记为 error/aborted，重载时按既有 error/aborted 投影跳过，
  不让半截回答进入下一轮上下文；是否保留展示需讨论。
- **中途重试**：讨论是否把「流已开始后的 transport 中断」纳入可重试；若纳入，需设计重复输出处理
  （已发 delta 去重 / 截断重放），并更新 `agent-runtime.feature` 的 `retry-classification-structured` 与单测。
- **规格**：若上述任一项改变行为合约，更新 `llmanspec/specs/agent-runtime/` 与 TUI 相关规格。

## Non-goals

- 不修复 provider 端点本身（`tufa:8731` 属本机代理，不在本仓）。
- 不在本 change 内处理上游网络故障的运维。

## Open Questions

- 错误提示应显示在消息块上方还是下方？是否需要独立「本轮已结束」指示？
- 截断的 assistant 消息：持久化但标记 error，还是完全不落盘？
- 中途重试的重复输出如何处理（丢弃已发 delta / 让用户看到重放 / 不重试）？
- 是否需要在输入框状态行显示「上一轮异常结束」，并提供重试入口？

## 触发证据

- `~/.xylitol/logs/xylitol.log`：`07:31:40.569 WARN xylitol::react - model.stream failed …`
- `~/.xylitol/logs/provider-trace.jsonl`：`agent.turn phase=end`，`turn_id=890981b1-…`
- `~/.xylitol/sessions/207010ac-…/log/000001.jsonl`：截断 assistant 消息时间戳与错误同刻。
- `crates/xylitol-runtime/src/agent/runtime/retry.rs:12`：`RETRYABLE_RE` 不含 `Transport error` / `decoding response body`。
