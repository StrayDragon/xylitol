# language: zh-CN
# purpose: 产品 TUI 内置工具 ask 提供澄清问卷，经 Choice 槽作答并落 scrollback 人话摘要。
@flow
功能: app-tui-ask

  @req:r1167
  规则: tui-only-registration
    产品 TUI 装配的 ToolSet 须含内置工具 ask；Print 与非 TUI composition 不得注册 ask。

    场景: TUI登记问卷
      假如 产品以 TUI 面启动
      当 查询装配后的 ToolSet
      那么 含名为 ask 的内置工具

    场景: print省略问卷
      假如 产品以 Print 面启动
      当 查询装配后的 ToolSet
      那么 不含名为 ask 的工具
  @req:r1168
  规则: choice-slot-mount
    当 ask 工具执行等待用户时，产品 TUI 须在 editor 槽挂载 ChoicePrompt（解冻 EditorSlot::Choice）；不得使用 stderr 数字菜单。

    场景: 挂载选择槽
      假如 ask 工具已开始等待用户
      当 产品 TUI 渲染 editor 槽
      那么 槽为 ChoicePrompt 且标题含 Ask
  @req:r1169
  规则: skip-success
    用户 Skip 或 Esc 须使 ask 以成功结构化结果返回（status=skipped）；不得将 skip 表示为 tool error；Abort/取消整轮 不得伪装为 skip。

    场景: Esc跳过成功
      假如 ChoicePrompt 因 ask 打开
      当 按 Esc
      那么 ask 工具结果为 status skipped 成功 JSON
  @req:r1170
  规则: answered-payload
    用户提交 须返回 status=answered 与 answers（含 question id 与所选 values/labels）；LLM 消费 JSON；人看 scrollback 人话。

    场景: 提交已作答
      假如 ChoicePrompt 因 ask 打开且用户已选选项
      当 提交
      那么 ask 工具结果为 status answered 且含 answers
  @req:r1171
  规则: scrollback-ask-rail
    ask 相关 scrollback 须使用固定左边轨与人话摘要（waiting/answered/skipped 语义色）；不得默认以 tool-*-bg 洗底或 raw JSON 作为人对人展示。

    场景: 回滚人类轨
      假如 ask 已结束（answered 或 skipped）
      当 渲染 scrollback
      那么 出现 Ask 人话摘要与左边轨且无 raw tool JSON 洗底
  @req:r1172
  规则: not-trust
    ask 不得替代 Trust 闸；Trust 仍走 app-tui-trust / bootstrap ChoicePrompt。

    场景: 信任未改
      假如 项目尚未信任
      当 启动需 Trust 闸的路径
      那么 仍走 Trust ChoicePrompt 而非 ask 工具
  @req:r3327
  规则: remote-approval-queue
    Choice 槽占用时，远端 approval/ask 到达 须排队（容量 1）；当前 ask 完成后 须按序挂载排队项；队满 须即时以拒绝载荷回应新请求（approval 回 approved=false）并通知条提示 + 记日志，不得静默覆盖在等 ask 或丢弃其 oneshot。由单测覆盖。

  @req:r3339
  规则: choice-review-tab-explicit
    ChoicePrompt 多问题问卷的 Review 页 须 以显式页状态表达；不得 以 tab==questions.len() 越界下标编码，任何移动 不得 panic。由单测覆盖。

  场景大纲: 问卷选择槽推进
    假如 选择槽处于 <from>，请求来源为 <source>
    当 执行 <event>
    那么 选择槽进入 <to>

    例子:
      | from       | source   | event        | to          |
      | 槽空闲     | 本机工具 | 挂载问卷     | 等待作答    |
      | 等待作答   | 本机工具 | 用户提交     | 已作答      |
      | 等待作答   | 本机工具 | 用户按Esc    | 已跳过      |
      | 已作答     | 本机工具 | 工具返回结果 | 槽空闲      |
      | 已跳过     | 本机工具 | 工具返回结果 | 槽空闲      |
      | 槽空闲     | 远端请求 | 挂载远端问卷 | 等待作答    |
      | 槽空闲     | 远端请求 | 队列已满     | 已拒绝      |
      | 已拒绝     | 远端请求 | 请求收尾     | 槽空闲      |
