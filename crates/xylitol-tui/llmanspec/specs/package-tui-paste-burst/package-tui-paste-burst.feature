# language: zh-CN
# purpose: crates/xylitol-tui 的 PasteBurst 检测器（非 bracketed paste 的 Enter 抑制）。

功能: package-tui-paste-burst

  @req:r1651
  规则: paste-burst-detector
    TUI 须 提供 PasteBurst 检测器（纯状态机），识别 non-bracketed paste burst：8 个或以上 plain characters 彼此间隔 8ms 内到达。检测器 须 暴露 on_plain_char(now) 喂入字符到达，should_insert_newline_instead_of_submit(now) 查询即将到来的 Enter 是否应插入 newline 而非 submit。检测器 不得 缓冲字符（editor 正常插入文本）；仅决定 Enter 行为。镜像 pi paste-burst.ts。
  @req:r1652
  规则: time-injected
    PasteBurst 方法 须 接受 Instant 参数（now）而非内部读 wall-clock，使测试经 c405 MockClock 确定性推进时间而无需 thread::sleep。editor（未来 port）将在各 call site 传入 clock.now()。这实现 c405 spec tt04（timing-injectable-clock）的 paste-burst 情形。
  @req:r1653
  规则: 回车抑制窗口
    检测到 burst（8+ chars 在 inter-char threshold 内）时，PasteBurst 须 打开 120ms enter-suppress 窗口，期间 should_insert_newline_instead_of_submit 返回 true，以及 30ms active-idle 窗口在字符间保持检测器 active。suppress 窗口在无新字符后过期，后续 Enter 须 正常 submit。reset() 须 清除所有状态（用于 non-printable keys、bracketed paste 或显式 disable）。

    场景大纲: 连发检测与回车抑制流程

      例子:
        | 当前步骤 | 分支 | 下一步 |
        | [开始] | plain 字符到达 | 累计连发计数 |
        | 累计连发计数 | 间隔≤8ms | 计数加一 |
        | 累计连发计数 | 间隔>8ms | 重新起算计数 |
        | 计数加一 | 计数未满 8 | 累计连发计数 |
        | 计数加一 | 计数达 8 | 打开抑制窗口 |
        | 重新起算计数 | Enter 到达 | [结束:提交] |
        | 打开抑制窗口 | 120ms 内 Enter | [结束:换行] |
        | 打开抑制窗口 | 120ms 无新字符 | 窗口过期 |
        | 窗口过期 | Enter 到达 | [结束:提交] |
        | 累计连发计数 | 非可打印键或显式粘贴 | 清空全部状态 |
        | 清空全部状态 | 下一字符 | 累计连发计数 |
# re-review(c2826): 复审结论——本 capability 管辖行为不变；分支内改动仅测试基建与可见性再导出（2026-09-28）

# re-review(c2827): 复审结论——本 capability 管辖行为不变；分支内改动为 BDD 场景落地、BDD 测试基建（steps/bindings/驱动旋钮与探针）与可见性再导出（2026-09-28）
