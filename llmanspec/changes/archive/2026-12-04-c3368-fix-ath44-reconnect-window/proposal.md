---
depends_on: []
title: ath44 重连窗口对齐真实进程延迟
needs_specs_change: false
branch: sdd/c3368-fix-ath44-reconnect-window
base_branch: main
base_sha: 12e4146218b26da31602bcc6d49f399b7773236f
---

## Why

`t_real_no_error_rows`（ath44 真重连）在 CI 偶发失败：等待 `LinkHealth::Up` 的窗口只有 3s，超时后仍非 Up（失败用例耗时 3.495s）。
该测试已用快速链路参数（`backoff_base` 50ms、`backoff_cap` 400ms、`survive_threshold` 80ms），退避不是瓶颈；
瓶颈是 CI 高负载下真实 serve 进程的 mux 握手与重订阅往返。

规格 `app-tui-host` 只要求「初始连接与重连各有宽限期、宽限内不得打扰信息面、超宽限上通知条」，未给数值上限；
本 change 不改产品行为，只把测试窗口调到能容纳真实进程延迟的量级。

## What Changes

- 测试引入命名常量 `RECONNECT_WINDOW`（10s）作为等待 `LinkHealth::Up` 的窗口，替换硬编码 3s。
- 断言失败信息附带当前 `link_health`，便于区分「未重连」与「重连慢」。
- 规格与产品链路参数不变（`needs_specs_change: false`）。
