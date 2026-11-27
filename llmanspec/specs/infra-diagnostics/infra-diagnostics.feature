# language: zh-CN
# purpose: 诊断在启动关键路径插入计时点并输出每步耗时。
@flow
功能: infra-diagnostics

  @req:r1437
  规则: timing-collector
    System 须提供 reset_timings、time label 与 print_timings，由 XYLITOL_TIMING 环境变量门控。

    场景: 计时收集器门控
      当 读取计时收集器边界
      那么 收集器由 XYLITOL_TIMING 门控且含重置与计时
  @req:r1438
  规则: timing-points
    System 须在 config load、ResourceLoader reload、ModelRegistry load、session restore 与 session create 插入 timing points。

    场景: 计时指向时关键路径
      当 读取计时调用点清单
      那么 启动关键路径含计时点
  @req:r1439
  规则: timing-output
    print_timings 须向 stderr 输出每步 ms 与 total。

    场景: 计时输出毫秒
      当 读取计时输出格式
      那么 每步 ms 与合计可观测

  场景大纲: 启动计时推进
    假如 计时处于 <from>，环境门控为 <gate>
    当 执行 <event>
    那么 计时进入 <to>

    例子:
      | from     | gate   | event        | to          |
      | 未启用   | 未设置 | 启动进程     | 已关闭      |
      | 未启用   | 已设置 | 启动进程带门控 | 已启用    |
      | 已启用   | 已设置 | 重置计时     | 已启用      |
      | 已启用   | 已设置 | 记录计时点   | 已记录      |
      | 已记录   | 已设置 | 打印计时     | 已输出      |
      | 已输出   | 已设置 | 重置计时     | 已启用      |
      | 已关闭   | 未设置 | 补设门控     | 已启用      |
      | 已启用   | 已设置 | 清除门控     | 未启用      |
      | 已记录   | 已设置 | 清除门控     | 未启用      |
      | 已输出   | 已设置 | 清除门控     | 未启用      |
