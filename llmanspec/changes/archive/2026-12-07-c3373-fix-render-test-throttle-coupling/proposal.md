---
depends_on: []
title: 渲染节流相关测试与真实时间解耦并补齐降级退出覆盖
needs_specs_change: true
branch: sdd/c3373-fix-render-test-throttle-coupling
base_branch: main
base_sha: 0419179edefe639bea13d9a83ad9ecc36678fb81
---

## Why

`xylitol-tui` 的 `try_render` 在距上次绘制不足 `MIN_RENDER_INTERVAL_MS`（16ms）时会跳过该帧。
多处测试把「必须被节流」或「必须没有绘制」当成断言，却让被测代码在真实时间里跑：负载一高，
两次调用间隔超过 16ms，节流自然失效，断言随即失败。全量 BDD 在 `--test-threads=64` 下已实际
出现该类偶发失败（`test_ath_c3400_render_overflow_degradation`、`test_unarmed_moved_no_full_frame`）。
这类断言测的是机器快慢，不是产品契约。

同时 `app-tui-host` 规格 r3371 要求「降级帧再次渲染仍失败时 须干净恢复终端并以 IO 错误退出」，
该分支在 `recover_from_render_error` 已实现，但没有任何场景覆盖。

## What Changes

- 引擎 `TUI` 增加可注入时钟（`set_clock`），渲染节流比较改用注入时钟而非 `Instant::elapsed`；
  默认仍为 `SystemClock`，产品行为不变。
- 四处依赖真实 16ms 窗口的测试改用 `MockClock`，断言不再随负载漂移。
- 两处「未武装 Moved 不得排帧」断言改为直接测量「没有排帧」，不再靠节流掩盖。
- `app-tui-host` 规格 r3371 增加场景「降级提示帧仍溢出则干净退出」，并补 BDD 步骤与绑定。

## Further Notes

五轮独立复审结论：0 CRITICAL。已知残余一处：r3371 的「错误路径运行时会走到 `TUI::finish`」只有静态护栏
（源码扫描要求 `session.tui.finish();` 位于 `detach_session()` 之后，且限定在 `run_host_loop` 函数体内）
与 `emergency_restore()` 兜底，缺少运行时证据——`run_host_loop` 固定接受具体的 `CrosstermTerminal`，
无法用 `TestTerminal` 驱动；若把循环内错误改成 `.await?` 早退，静态扫描仍通过而 `finish` 会被跳过。
终端可见状态由行为测试（`finish()` 后断言 stopped / 鼠标捕获 / 备用屏 / 会话态）覆盖，可接受；
「运行时到达性 + 错误传播形状」留待后续把 host 循环泛型化后再补。
