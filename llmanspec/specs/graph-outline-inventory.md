# 图方言大纲盘点（A/B/C）

范围：`llmanspec/specs/**/*.feature` 中挂 `@state` / `@flow` / `@nodes` / `@decision_table` 的场景大纲，共 68 张；以当前 git 树计数，不沿用 issue #14 的数字。

| 类 | 判据 | 本仓约束方式 |
|---|---|---|
| A | 表就是生产转移函数或规则表 | 大纲改回领域 GWT 步骤并去掉方言 tag；`cargo test` 用 `xylitol-test-support::spec_table` 读表逐行驱动生产函数 |
| B | 导航图，真逻辑在别的 `@req` 场景 | 保留 0 步图；规则正文写「可执行真源见 ...」指向可跑场景；图本身无 `#[scenario]` |
| C | 说不清生产入口 | 未出现 |

| # | feature 路径 | 场景名 | 方言 tag | 类 | 生产入口 | 现有测试入口 |
|---|---|---|---|---|---|---|
| 1 | `llmanspec/specs/agent-goal/agent-goal.feature` | 目标状态合法转移 | @state | A | `goal_transition(from,to)` @ `crates/xylitol-plugin-sdk/src/session/automation.rs:75` | `spec_goal_transitions_match_table`（读表驱动生产函数） |
| 2 | `llmanspec/specs/agent-workflow/agent-workflow.feature` | 任务状态转移 | @state | A | `task_transition(from,event)` @ `crates/xylitol-plugin-sdk/src/session/workflow.rs:52`；写入校验 `validate_workflow_status_delta` @ `workflow.rs:436` | `spec_task_transitions_match_table` |
| 3 | `llmanspec/specs/agent-runtime/agent-runtime.feature` | 阶段转换矩阵 | @state | A | `TurnCoordinator::transition` @ `crates/xylitol-runtime/src/agent/runtime/state.rs:146` | `spec_matrix_phase_transitions_match_table` |
| 4 | `llmanspec/specs/agent-runtime/agent-runtime.feature` | 中止处理推进 | @flow | B | 导航；真逻辑在 `@req` 场景「中止清除改向」「中止取消bang」 | BDD `#[scenario]`；图本身无绑定 |
| 5 | `llmanspec/specs/agent-runtime/agent-runtime.feature` | 模型流中止推进 | @flow | B | 导航；真逻辑在 `@req` 场景「中止丢弃SSE」 | BDD `#[scenario]`；图本身无绑定 |
| 6 | `llmanspec/specs/agent-session-store/agent-session-store.feature` | 跨进程写占用状态转换表 | @state | B | 导航；真逻辑在 `@req` 场景「第二次进程写入打开冲突」「锁释放时持有者丢弃」 | BDD `#[scenario]`；图本身无绑定 |
| 7 | `llmanspec/specs/agent-hooks/agent-hooks.feature` | hook瀑布链推进 | @flow | B | 导航；规则正文无独立生产转移函数 | 无绑定（插件单测覆盖） |
| 8 | `llmanspec/specs/agent-llm-projection/agent-llm-projection.feature` | 会话消息投影推进 | @flow | B | 导航；真逻辑在 `@req` 场景「提醒行先于用户消息投影」 | BDD `#[scenario]`；图本身无绑定 |
| 9 | `llmanspec/specs/agent-prompt/agent-prompt.feature` | 系统提示装配顺序推进 | @state | B | 导航；真逻辑在 `@req` 场景「技能变更在下一 turn_pre 注入提醒」等 | BDD `#[scenario]`；图本身无绑定 |
| 10 | `llmanspec/specs/agent-session/agent-session.feature` | bang 生命周期投影推进 | @flow | B | 导航；真逻辑在 `@req` 场景「中断bang模型投影」「中断bang排除与完成对拍」 | BDD `#[scenario]`；图本身无绑定 |
| 11 | `llmanspec/specs/agent-session/agent-session.feature` | bang生命周期条目推进 | @flow | B | 导航；真逻辑在 `@req` 场景「前缀 epoch 稳定」等 | BDD `#[scenario]`；图本身无绑定 |
| 12 | `llmanspec/specs/agent-subagent/agent-subagent.feature` | 子代理装配推进 | @flow | B | 导航；真逻辑在 `@req` 场景「配置子代理注册只读工具」 | BDD `#[scenario]`；图本身无绑定 |
| 13 | `llmanspec/specs/agent-todo/agent-todo.feature` | 待办快照推进 | @state | B | 导航；真逻辑在 `@req` 场景「待办快照最新胜出」 | BDD `#[scenario]`；图本身无绑定 |
| 14 | `llmanspec/specs/agent-tools/agent-tools.feature` | 工具批窗口推进 | @flow | B | 导航；真逻辑在 `@req` 场景「MCP带前缀为硬屏障」 | BDD `#[scenario]`；图本身无绑定 |
| 15 | `llmanspec/specs/agent-workflow/agent-workflow.feature` | 容器阶段判定 | @state | B | 导航；真逻辑在 `@req` 场景「workflow 中间件按状态注入」 | BDD `#[scenario]`；图本身无绑定 |
| 16 | `llmanspec/specs/app-tui-ask/app-tui-ask.feature` | 问卷选择槽推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（单测覆盖） |
| 17 | `llmanspec/specs/app-tui-bridge/app-tui-bridge.feature` | 忙碌相位推进 | @state | B | 导航；真逻辑在 `@req` 场景「忙碌生命周期直到agent结束无头」 | BDD `#[scenario]`；图本身无绑定 |
| 18 | `llmanspec/specs/app-tui-commands/app-tui-commands.feature` | 会话生命周期命令推进 | @flow | B | 导航；真逻辑在 `@req` 场景「会话生命周期动词经缝」 | BDD `#[scenario]`；图本身无绑定 |
| 19 | `llmanspec/specs/app-tui-commands/app-tui-commands.feature` | 命令执行类分流 | @state | B | 导航；真逻辑在 `@req` 场景「bang行内效果运行期间bang」 | BDD `#[scenario]`；图本身无绑定 |
| 20 | `llmanspec/specs/app-tui-fixed-zone/app-tui-fixed-zone.feature` | 固定区停靠推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（harness 帧断言） |
| 21 | `llmanspec/specs/app-tui-host/app-tui-host.feature` | 订阅寿命推进 | @flow | B | 导航；真逻辑在 `@req` 场景「agent结束保留复用订阅」 | BDD `#[scenario]`；图本身无绑定 |
| 22 | `llmanspec/specs/app-tui-host/app-tui-host.feature` | 重载合作取消推进 | @flow | B | 导航；真逻辑在 `@req` 场景「attach重载取消停止后续步骤」 | BDD `#[scenario]`；图本身无绑定 |
| 23 | `llmanspec/specs/app-tui-host/app-tui-host.feature` | 重连退避推进 | @flow | B | 导航；真逻辑在 `@req` 场景「重连退避升级」「重连过期生成已丢弃」 | BDD `#[scenario]`；图本身无绑定 |
| 24 | `llmanspec/specs/app-tui-host/app-tui-host.feature` | 连接宽限推进 | @state | B | 导航；真逻辑在 `@req` 场景「重连宽限然后提示条」 | BDD `#[scenario]`；图本身无绑定 |
| 25 | `llmanspec/specs/app-tui-input/app-tui-input.feature` | 取消键分流推进 | @flow | B | 导航；真逻辑在 `@req` 场景「忙碌中止与空闲退出键无头」与「场景大纲: 取消键裁决表」 | BDD `#[scenario]`；图本身无绑定 |
| 26 | `llmanspec/specs/app-tui-mouse-actions/app-tui-mouse-actions.feature` | 指针捕获闩推进 | @state | A | `PointerPipeline::on_mouse` @ `crates/xylitol-tui/src/pointer.rs:457` | `spec_pointer_latch_matches_table` |
| 27 | `llmanspec/specs/app-tui-mouse-actions/app-tui-mouse-actions.feature` | gutter 拖拽推进 | @state | A | `ApplicationOwnedRuntime::handle_mouse` 的 gutter 分支 @ `crates/xylitol-tui/src/application_owned_runtime.rs:310` | `spec_gutter_drag_matches_table` |
| 28 | `llmanspec/specs/app-tui-preview/app-tui-preview.feature` | 场景槽开合推进 | @state | B | 导航；真逻辑在 `@req` 场景「designing目录列出场景」「选择场景注入画布」 | BDD `#[scenario]`；图本身无绑定 |
| 29 | `llmanspec/specs/app-tui-session-tree/app-tui-session-tree.feature` | 会话树活树操作推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（harness 覆盖） |
| 30 | `llmanspec/specs/app-tui-storage/app-tui-storage.feature` | 通道写路径推进 | @flow | B | 导航；真逻辑在 `@req` 场景「编辑器历史持久化与合并」「编辑器历史合并召回顺序」 | BDD `#[scenario]`；图本身无绑定 |
| 31 | `llmanspec/specs/app-tui-transcript/app-tui-transcript.feature` | 可展开块折叠推进 | @flow | B | 导航；真逻辑在 `@req` 场景「run-code-details-visible」「run-code-no-details-fallback」 | BDD `#[scenario]`；图本身无绑定 |
| 32 | `llmanspec/specs/app-tui/app-tui.feature` | 面板槽生命周期推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（单测覆盖） |
| 33 | `llmanspec/specs/cli-entry/cli-entry.feature` | 本机Host确保推进 | @flow | B | 导航；真逻辑在 `@req` 场景「关闭确保时未在听失败」「显式非默认口未在听不拉起」等 | BDD `#[scenario]`；图本身无绑定 |
| 34 | `llmanspec/specs/cli-plugin-command/cli-plugin-command.feature` | 外部插件委派推进 | @flow | B | 导航；真逻辑在 `@req` 场景「列出插件」 | BDD `#[scenario]`；图本身无绑定 |
| 35 | `llmanspec/specs/cli-print/cli-print.feature` | 思考块相位推进 | @state | B | 导航；真逻辑在 `@req` 场景「思考流至stderr仅」「新消息打断未闭合思考块」 | BDD `#[scenario]`；图本身无绑定 |
| 36 | `llmanspec/specs/domain-compaction/domain-compaction.feature` | 回合收尾压缩分流推进 | @flow | B | 导航；真逻辑在 `@req` 场景「溢出重试成功」「溢出一次」等 | BDD `#[scenario]`；图本身无绑定 |
| 37 | `llmanspec/specs/domain-security/domain-security.feature` | 信任解析优先级推进 | @flow | B | 导航；真逻辑在 `@req` 场景「覆盖胜出」「无输入自动信任」等 | BDD `#[scenario]`；图本身无绑定 |
| 38 | `llmanspec/specs/infra-bash/infra-bash.feature` | bash执行结局流程 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（单测覆盖） |
| 39 | `llmanspec/specs/infra-clipboard/infra-clipboard.feature` | 剪贴板写出回退链 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（单测覆盖） |
| 40 | `llmanspec/specs/infra-dap/infra-dap.feature` | DAP后端相位转移 | @state | A | `AgentPhase` 与 `mark_dead_on_transport_text` @ `plugins/xylitol-official-plugin-dap/src/lib.rs:109` | `spec_phase_transitions_match_table` |
| 41 | `llmanspec/specs/infra-diagnostics/infra-diagnostics.feature` | 启动计时推进 | @flow | B | 导航；真逻辑在 `@req` 场景「计时输出毫秒」 | BDD `#[scenario]`；图本身无绑定 |
| 42 | `llmanspec/specs/infra-fff-search/infra-fff-search.feature` | 索引相位推进 | @state | B | 导航；真逻辑在 `@req` 场景「索引按工作区隔离」 | BDD `#[scenario]`；图本身无绑定 |
| 43 | `llmanspec/specs/infra-image/infra-image.feature` | 图片载荷装配推进 | @flow | B | 导航；真逻辑在 `@req` 场景「路径至图片部件」 | BDD `#[scenario]`；图本身无绑定 |
| 44 | `llmanspec/specs/infra-lsp/infra-lsp.feature` | LSP后端相位转移 | @state | A | `AgentPhase` 与 `mark_dead_on_transport` @ `plugins/xylitol-official-plugin-lsp/src/lib.rs:99` | `spec_phase_transitions_match_table` |
| 45 | `llmanspec/specs/infra-mcp/infra-mcp.feature` | 工具表冻结生命周期 | @state | A | `begin_tool_gating` / `freeze_tools` / `reopen_tools_for_regate` @ `crates/xylitol-runtime/src/agent/capabilities/tools_ops.rs:65` | `spec_tool_freeze_matches_table` |
| 46 | `llmanspec/specs/infra-mcp/infra-mcp.feature` | 租约相位推进 | @state | A | `ResourcePool::acquire/release` @ `crates/xylitol-plugin-sdk/src/resource_lease.rs:100`；`LeasePhase` @ `plugins/xylitol-official-plugin-mcp/src/hub.rs:29` | `spec_lease_phase_matches_table` |
| 47 | `llmanspec/specs/infra-observability/infra-observability.feature` | 观测后端装配推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（kernel ErrorSink 单测） |
| 48 | `llmanspec/specs/infra-otel/infra-otel.feature` | 生成观测收口推进 | @state | B | 导航；真逻辑在 `@req` 场景「OTLP生成中止刷出无头」 | BDD `#[scenario]`；图本身无绑定 |
| 49 | `llmanspec/specs/infra-otel/infra-otel.feature` | 回合终态推进 | @state | B | 导航；真逻辑在 `@req` 场景「回合正常完成不错误」 | BDD `#[scenario]`；图本身无绑定 |
| 50 | `llmanspec/specs/infra-plugin/infra-plugin.feature` | mcp 声明注册状态转换表 | @state | B | 导航；真逻辑在 `@req` 场景「未批准插件不注册工具」「批准后注册为 MCP 工具」 | BDD `#[scenario]`；图本身无绑定 |
| 51 | `llmanspec/specs/infra-process/infra-process.feature` | 子进程生命周期推进 | @flow | B | 导航；真逻辑在 `@req` 场景「子项等待带回收守卫」 | BDD `#[scenario]`；图本身无绑定 |
| 52 | `llmanspec/specs/infra-provider/infra-provider.feature` | chunk流终态推进 | @flow | B | 导航；真逻辑在 `@req` 场景「终态校验器拒绝终态后产出」 | BDD `#[scenario]`；图本身无绑定 |
| 53 | `llmanspec/specs/protocol-app/protocol-app.feature` | 信封往返推进 | @flow | B | 导航；真逻辑在 `@req` 场景「工作流事件往返保真」 | BDD `#[scenario]`；图本身无绑定 |
| 54 | `llmanspec/specs/runtime-config/runtime-config.feature` | 注入器三层覆盖推进 | @flow | B | 导航；真逻辑在 `@req` 场景「context_inject 重复 id 报错」 | BDD `#[scenario]`；图本身无绑定 |
| 55 | `llmanspec/specs/runtime-model-registry/runtime-model-registry.feature` | 模型注册表重载推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（运行时与内核单测） |
| 56 | `llmanspec/specs/runtime-resource-discovery/runtime-resource-discovery.feature` | 资源重载生命周期推进 | @flow | B | 导航；真逻辑在 `@req` 场景「技能热重载信任门控」 | BDD `#[scenario]`；图本身无绑定 |
| 57 | `llmanspec/specs/server-core/server-core.feature` | 就绪阶段转换表 | @state | A | `Gateway::set_host/mark_shutting_down/mark_failed` @ `crates/xylitol-serve/src/listen.rs:387` | `spec_readiness_matches_table` |
| 58 | `llmanspec/specs/server-core/server-core.feature` | 会话槽生命周期推进 | @state | A | `on_last_subscriber_gone` / `linger_evict_if_idle` / `gated_subscribe` @ `crates/xylitol-serve/src/occupancy/host.rs:1866` | `spec_slot_lifecycle_matches_table` |
| 59 | `llmanspec/specs/server-core/server-core.feature` | 再同步恢复推进 | @flow | B | 导航；真逻辑在 `@req` 场景「再同步恢复」 | BDD `#[scenario]`；图本身无绑定 |
| 60 | `llmanspec/specs/server-core/server-core.feature` | 审批条目状态转换表 | @state | A | `ReverseRpcGateway::handle_respond` @ `crates/xylitol-serve/src/occupancy/ws.rs:163` | `spec_approval_entries_match_table` |
| 61 | `llmanspec/specs/test-bdd/test-bdd.feature` | 场景绑定推进 | @flow | B | 导航；真逻辑在 `@req` 场景「BDD隔离目标已绑」 | BDD `#[scenario]`；图本身无绑定 |
| 62 | `llmanspec/specs/test-fake-provider/test-fake-provider.feature` | 假厂商场景回放推进 | @flow | B | 导航；真逻辑在 `@req` 场景「场景编排形状」 | BDD `#[scenario]`；图本身无绑定 |
| 63 | `llmanspec/specs/test-infra/test-infra.feature` | 临时产物清理推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（fixture self-check） |
| 64 | `llmanspec/specs/test-provider-integration/test-provider-integration.feature` | 命令值解析推进 | @state | B | 导航；真逻辑在 `@req` 场景「shell命令值执行」 | BDD `#[scenario]`；图本身无绑定 |
| 65 | `llmanspec/specs/test-qa-gate/test-qa-gate.feature` | 日常门禁执行推进 | @flow | B | 导航；真逻辑在 `@req` 场景「复杂度门禁单一真源」 | BDD `#[scenario]`；图本身无绑定 |
| 66 | `llmanspec/specs/test-standards/test-standards.feature` | 测试分层归属推进 | @flow | B | 导航；真逻辑在 `@req` 场景「会话子组件已测」 | BDD `#[scenario]`；图本身无绑定 |
| 67 | `llmanspec/specs/user-experience/user-experience.feature` | 会话图边追加推进 | @flow | B | 导航；真逻辑在 `@req` 场景「未知键错误可操作」 | BDD `#[scenario]`；图本身无绑定 |
| 68 | `llmanspec/specs/workspace-assembly/workspace-assembly.feature` | 插件装配推进 | @flow | B | 导航；规则正文无独立转移函数 | 无绑定（装配单测） |

## A 类读表测试落点

| 场景名 | 测试 | 位置 |
|---|---|---|
| 阶段转换矩阵 | `spec_matrix_phase_transitions_match_table` | ``crates/xylitol-runtime/src/agent/runtime/state.rs`` |
| 目标状态合法转移 | `spec_goal_transitions_match_table` | ``crates/xylitol-plugin-sdk/src/session/automation.rs`` |
| 任务状态转移 | `spec_task_transitions_match_table` | ``crates/xylitol-plugin-sdk/src/session/workflow.rs`` |
| 指针捕获闩推进 | `spec_pointer_latch_matches_table` | ``crates/xylitol-tui/src/pointer.rs`` |
| gutter 拖拽推进 | `spec_gutter_drag_matches_table` | ``crates/xylitol-tui/src/application_owned_runtime.rs`` |
| DAP后端相位转移 | `spec_phase_transitions_match_table` | ``plugins/xylitol-official-plugin-dap/src/lib.rs`` |
| LSP后端相位转移 | `spec_phase_transitions_match_table` | ``plugins/xylitol-official-plugin-lsp/src/lib.rs`` |
| 工具表冻结生命周期 | `spec_tool_freeze_matches_table` | ``crates/xylitol-runtime/src/agent/capabilities/mod.rs`` |
| 租约相位推进 | `spec_lease_phase_matches_table` | ``plugins/xylitol-official-plugin-mcp/src/hub.rs`` |
| 就绪阶段转换表 | `spec_readiness_matches_table` | ``crates/xylitol-serve/src/listen.rs`` |
| 会话槽生命周期推进 | `spec_slot_lifecycle_matches_table` | ``crates/xylitol-serve/src/occupancy/host.rs`` |
| 审批条目状态转换表 | `spec_approval_entries_match_table` | ``crates/xylitol-serve/src/occupancy/ws.rs`` |

## 读表口径

`xylitol-test-support::spec_table::read_outline` 经 `gherkin` 结构化 AST 读 `例子:` 表，并要求该大纲 `has_steps`（有真实步骤）；0 步方言大纲的表也能读到，但读表测试拒绝把它当成已执行行。
`vendor/gherkin` 的 `excluded_scenario_outline` 已补 examples 关键字，0 步大纲的 `例子:` 不再被吃进 description。

## 已知约束

规则正文中以 `场景` 开头的行会被 gherkin 当成场景关键字，导致解析失败；指向句一律以「可执行真源见」起头。
0 步大纲的 `例子:` 之后不得再有正文行（gherkin 与 `llman-sdd validate` 都会报解析错误），指向句须写在 `规则:` 名下、大纲之前。
