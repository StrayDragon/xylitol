# language: zh-CN
# purpose: 会话级目标：goal 事实、每轮 evaluator、逐 turn 续跑与 loop 交互。

功能: agent-goal

  @req:r3299
  规则: goal-facts
    System 须将 GoalDefined / GoalStateChanged / GoalEvaluated 以 `custom_type = "automation"` 的 CustomEntry 追加到会话分支；goal 状态 须由事实投影重建，不得覆盖历史；事实 须按 branch_id 过滤，fork 子分支 不得继承父 goal；同一 branch 同时最多一个 active goal；未知 goal fact 须忽略并告警，不得阻塞旧 session 加载。

    场景: goal 事实按分支落盘可重建
      假如 会话分支上已追加 GoalDefined、GoalEvaluated 与 GoalStateChanged 自定义条目
      当 从该分支投影重建 goal 状态
      那么 goal 状态由事实重建且不覆盖历史

    场景: fork 子分支不继承父 goal
      假如 父分支存在 active goal 且 fork 出子分支
      当 在子分支查询 active goal
      那么 子分支无继承的 active goal

  @req:r3300
  规则: 目标评估器
    GoalEvaluator 须在每轮 settle 后使用当前 session model 独立判定，不带工具；输入 须含 acceptance、transcript 与 evidence；acceptance 上限 4000 字符；verdict 闭集为 met / not_met / impossible / invalid；met 无 evidence 须按 not_met；连续 3 次调用失败或非法 须转为 blocked；max_iterations 缺省 256，iterations_used 只计 GoalEvaluated。

    @decision_table
    场景大纲: goal evaluator 判定

      例子:
        | verdict | evidence | 结论 |
        | met | 有 | met |
        | met | 无 | not_met |
        | not_met | * | not_met |
        | impossible | * | impossible |
        | invalid | * | invalid |
        | * | * | invalid |
  @req:r3301
  规则: 目标续跑决策
    settle 阶段 须读取当前 branch 的 active goal；无 goal 时保持原行为；met + evidence 须追加 GoalEvaluated(met) 与 GoalStateChanged(done) 并 Stop；not_met 须追加 GoalEvaluated(not_met) 并 Continue，达到 max_iterations 须 blocked + Stop；not_met 的 reason 须作为下一条提交的用户消息（下一轮指导）；该指导 须以 `<system-reminder>` 开闭标签整包包裹（与 context_reminder 同约定），投影给模型 须保留标签；端侧 须按系统消息呈现，不得伪装为真人输入样式；impossible 须 failed + Stop；pause / cancel 后 不得再调用 evaluator，pending 结果须丢弃；goal 续跑 须逐 turn 续跑（evaluator 在 turn 收尾投递下一条提交，新 turn 独立 AgentStart/AgentEnd），不得在同一 turn 内续跑或新增第二 admission。

    @decision_table
    场景大纲: goal 续跑决策

      例子:
        | goal | verdict | evidence | max_iterations | 结论 |
        | 无 | * | * | * | 原行为 |
        | 有 | met | 有 | * | done + Stop |
        | 有 | met | 无 | * | not_met + Continue |
        | 有 | not_met | * | 未达 | Continue |
        | 有 | not_met | * | 达到 | blocked + Stop |
        | 有 | impossible | * | * | failed + Stop |
        | 有 | pause/cancel | * | * | 不调用 evaluator，pending 丢弃 |
        | * | * | * | * | blocked |
  @req:r3302
  规则: 目标循环互斥
    active goal 存在时，同 branch 的 loop tick 须记 RunSkipped(goal_active) 且不得启动 turn；goal done 后 c3207 engine 须追加 ScheduleStateChanged(paused, reason=goal_done)，不得删除 schedule 事实；goal 续跑与 loop tick 不得并行驱动同一 session。

  @req:r3318
  规则: 目标状态转移
    goal 状态写入 必须 经合法转移表：Open→{Running, Paused, Cancelled}；Running→{Done, Failed, Blocked, Paused, Cancelled}；Blocked→{Running, Done, Failed, Paused, Cancelled}；Paused→{Running, Cancelled}；Done / Failed / Cancelled 为终态 必须 锁定。非法转移 必须 拒绝并回 LLM 可见错误；存量事实流 必须 按同表容忍投影（保留最后合法态）。转移闭集 须以本大纲固定，并由 cargo test 逐行驱动生产转移函数对拍；表外组合 须拒绝。

    @state
    场景大纲: 目标状态合法转移

      例子:
        | 当前 | 触发 | 目标 |
        | [开始] | 创建目标 | Open |
        | Open | 启动 | Running |
        | Open | 暂停 | Paused |
        | Open | 取消 | [结束:Cancelled] |
        | Running | 达成 | [结束:Done] |
        | Running | 失败 | [结束:Failed] |
        | Running | 阻塞 | Blocked |
        | Running | 暂停 | Paused |
        | Running | 取消 | [结束:Cancelled] |
        | Blocked | 恢复 | Running |
        | Blocked | 达成 | [结束:Done] |
        | Blocked | 失败 | [结束:Failed] |
        | Blocked | 暂停 | Paused |
        | Blocked | 取消 | [结束:Cancelled] |
        | Paused | 恢复 | Running |
        | Paused | 取消 | [结束:Cancelled] |
