# language: zh-CN
# purpose: Print 模式（非交互）输出渲染 — TextDelta 流式 stdout、reasoning 流式 stderr 与工具摘要。

功能: cli-print

  @req:r34
  规则: streaming-output
    Print 模式下 System 须实时将 agent 文本输出流式写入 stdout。

    场景: print流增量仅
      当 渲染 print 事件流到缓冲
      那么 stdout 恰为增量拼接且无前缀重复
  @req:r43
  规则: tool-display
    Print 模式下 System 须显示工具执行名称与结果摘要。

    场景: print显示工具名称与摘要
      当 渲染含工具执行的事件流到缓冲
      那么 工具名与结果摘要按人话格式生成
  @req:r49
  规则: thinking-to-stderr
    Print 模式下 System 须将 reasoning/thinking 内容流式写入 stderr（非 stdout），使正式答案不被污染，包裹于 <think>...</think>；模型已自行发出 <think> 标签时 不得双重包裹。

    场景: 思考流至stderr仅
      当 以 thinking 与自带标签两种流分别渲染 print 输出
      那么 stdout 仅含正文且标签包裹只此一份

    场景: 新消息打断未闭合思考块
      当 以含未闭合思考块的多消息流渲染 print 输出
      那么 stderr 标签开闭配对且 stdout 仅正文

    场景: 闭合标签跨片只写一份
      当 以闭合标签跨片的思考流渲染 print 输出
      那么 stderr 闭合标签只出现一份

    @transitions
    场景大纲: 思考块相位推进
      假如 思考块处于 <from> 且守卫为 <guard>
      当 发生 <event>
      那么 进入 <to>

      例子:
        | from   | event            | to           | guard                    |
        | 块外   | 思考增量无自带标签 | 块内未闭合   | 增量不含 <think>         |
        | 块外   | 思考增量带开标签   | 块内未闭合   | 模型自带 <think>         |
        | 块内未闭合 | 思考增量带闭标签 | 块内已闭合 | 增量含 </think>        |
        | 块内未闭合 | 正文增量       | 块外         | 先补 </think> 再写正文   |
        | 块内未闭合 | 消息开始或结束 | 块外         | 先补 </think>            |
        | 块内已闭合 | 正文增量       | 块外         |                          |
        | 块内已闭合 | 再次思考增量   | 块内未闭合   | 闭标签已写过不再补       |
        | 块外   | 再次思考增量   | 块内未闭合   | 新一轮思考开始           |

  @req:r52
  规则: message-dedup
    Print 模式下 System 须仅将增量 TextDelta 写入 stdout，不得将累积 MessageUpdate payload 写入 stdout，以避免前缀重复输出。

    场景: print无累积载荷
      当 渲染 print 事件流到缓冲
      那么 stdout 恰为增量拼接且无前缀重复
  @req:r3325
  规则: no-user-echo
    Print 模式 不得回显会话 user 行（含 goal 续跑指导）；输出 须只由 TextDelta、工具摘要与错误/归因构成。续跑指导的 `<system-reminder>` 标签 不得出现在 print stdout。

  @req:r55
  规则: error-nonzero-exit
    Print 模式在 XyEvent 流中出现 Error（或等价不可恢复失败）时，进程 须以非零退出码结束；无此类错误且 turn 正常结束（含 should_stop_after_step）时 须以零退出。AgentEnd.reason 为 Some 时 须向 stderr 输出一行归因摘要；None 时 不得新增输出。工具单次失败但 ReAct 继续时 不得仅因此非零退出。

    场景: print错误非零工具失败零
      当 渲染含错误的事件流到缓冲
      那么 错误返回驱动错误而工具单败不退出
      当 渲染含单次工具失败的事件流到缓冲
      那么 单次工具失败不产生驱动错误

  场景大纲: print事件去向矩阵
    假如 事件为 <event>，agent 结束原因为 <reason>，流中出现错误为 <error>
    当 渲染 print 事件流
    那么 退出码为 <exit> 且去向为 <sink>

    例子:
      | event        | reason | error | exit | sink             |
      | TextDelta    | 无     | 否    | 零   | 仅stdout正文     |
      | MessageUpdate| 无     | 否    | 零   | 丢弃累积载荷     |
      | 工具执行     | 无     | 否    | 零   | stdout摘要       |
      | 思考增量     | 无     | 否    | 零   | 仅stderr且标签配对 |
      | user行       | 无     | 否    | 零   | 不回显           |
      | 工具单次失败 | 无     | 否    | 零   | stdout摘要       |
      | 任意事件     | 有     | 否    | 零   | stderr归因一行   |
      | 任意事件     | 无     | 是    | 非零 | stderr错误       |
