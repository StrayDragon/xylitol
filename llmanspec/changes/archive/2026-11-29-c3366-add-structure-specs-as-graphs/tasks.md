# Tasks

- [x] 1.1 `domain-security` `@req:r73` 追加 `@flow` 场景大纲（信任解析管线），列族 `from/event/to/guard`，6 行对正文 6 级优先级。
- [x] 1.2 跑 `llman-sdd spec transitions`、`llman-sdd validate --specs --strict`、`llman-sdd studio validate --specs`，全绿。
- [x] 2.1 `domain-compaction` `@req:r1408` 追加 `@flow` 场景大纲（回合收尾压缩分流），15 行对 overflow Case1 先于 threshold Case2。
- [x] 2.2 门禁复跑全绿（strict 60/60，studio PASS）。
- [x] 3.1 `app-tui-input` `@req:r1294` 追加 `@flow` 场景大纲（取消键分流），13 行对忙碌/overlay/编辑器/退出四级顺序。
- [x] 3.2 门禁复跑全绿（strict 60/60，studio PASS）。
- [x] 4.1 `cli-entry` `@req:r1391` 追加 `@flow` 场景大纲（本机 Host 确保），13 行对确保目标/探测/版本裁决/替换/拉起/就绪。
- [x] 4.2 门禁复跑全绿（strict 60/60，studio PASS）。
- [x] 5.1 `runtime-model-registry` `@req:r3030` 追加 `@flow` 场景大纲（重载模型注册表），12 行对读取/重建/回落/thinking。
- [x] 5.2 门禁复跑全绿（strict 60/60，studio PASS）。
- [x] 6.1 `infra-mcp` `@req:r3294` 追加 `@transitions` 场景大纲（租约相位推进），6 行对 Leased/IdleGrace/Closed。
- [x] 6.2 门禁复跑全绿（strict 60/60，studio PASS，warning 回落到 2）。
- [x] 7.1 `server-core` `@req:r2932` 追加 `@transitions` 场景大纲（会话槽生命周期），8 行对占用/宽限/驱逐。
- [x] 7.2 门禁复跑全绿（strict 60/60，studio PASS，warning 回落到 2）。
- [x] 8.1 `server-core` `@req:r1808` 追加 `@flow` 场景大纲（再同步恢复），4 行对收到要求→重置水位→重新订阅→重放。
- [x] 8.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 9.1 `agent-runtime` `@req:r1028` 追加 `@flow` 场景大纲（中止处理），6 行对投递/取消/清 steer/保留 follow_up。
- [x] 9.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 10.1 `agent-runtime` `@req:r1030` 追加 `@flow` 场景大纲（模型流中止），4 行对取消→停止 poll→drop stream→aborted。
- [x] 10.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 11.1 `agent-session` `@req:r1073` 追加 `@flow` 场景大纲（bang 生命周期投影），7 行对 running/done/中断/排除。
- [x] 11.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 12.1 `app-tui-host` `@req:r1272` 追加 `@flow` 场景大纲（重连退避），7 行对连接/断开/升级/归零/旧代帧。
- [x] 12.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 13.1 `app-tui-host` `@req:r1273` 追加 `@transitions` 场景大纲（连接宽限），8 行对在线/宽限/已提示断线。
- [x] 13.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 14.1 `app-tui-host` `@req:r1265` 追加 `@flow` 场景大纲（订阅寿命），8 行对启动订阅/续传/重订/退出关闭。
- [x] 14.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 15.1 `app-tui-host` `@req:r1267` 追加 `@flow` 场景大纲（重载合作取消），7 行对发起/取消/完成/收尾。
- [x] 15.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 16.1 `app-tui-bridge` `@req:r1180` 追加 `@transitions` 场景大纲（忙碌相位），8 行对提交/steer/AgentEnd/错误。
- [x] 16.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 17.1 `infra-fff-search` `@req:r2980` 追加 `@transitions` 场景大纲（索引相位），6 行对未建/全量/部分。
- [x] 17.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 18.1 `cli-print` `@req:r49` 追加 `@transitions` 场景大纲（思考块相位），8 行对块外/块内未闭合/块内已闭合。
- [x] 18.2 门禁复跑全绿（strict 60/60，studio PASS，warning 回落 2）。
- [x] 19.1 `app-tui-commands` `@req:r1197` 追加 `@transitions` 场景大纲（命令执行类分流），9 行对空闲/独占/行内/排队。
- [x] 19.2 门禁复跑全绿（strict 60/60，studio PASS，warning 回落 2）。
- [x] 20.1 `agent-todo` `@req:r1123` 追加 `@transitions` 场景大纲（待办快照），10 行对无快照/已建/已更新。
- [x] 20.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）；首版 E4 trap state 已补空表清除边修复。
- [x] 21.1 `app-tui-commands` `@req:r1190` 追加 `@flow` 场景大纲（会话生命周期命令），9 行对 new/clone/name 与忙碌裁决。
- [x] 21.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）；首版 E3 两次报不可达，改为单入口加守卫分支后修复。
- [x] 22.1 `infra-otel` `@req:r1474` 追加 `@transitions` 场景大纲（生成观测收口），5 行对观测中/已完成/已中止。
- [x] 22.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）；首版两次 E4 trap state，去终态出边后修复。
- [x] 23.1 `infra-otel` `@req:r1478` 追加 `@transitions` 场景大纲（回合终态），3 行对回合中/已完成/已中止。
- [x] 23.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 24.1 `app-tui-preview` `@req:r2907` 追加 `@transitions` 场景大纲（场景槽开合），6 行对已关闭/已打开。
- [x] 24.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 25.1 `app-tui-mouse-actions` `@req:r3336` 追加 `@transitions` 场景大纲（指针捕获闩），6 行对未捕获/已捕获。
- [x] 25.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）；首版重复正文行致解析失败，删重复行后修复。
- [x] 26.1 `agent-tools` `@req:r1151` 追加 `@flow` 场景大纲（工具批窗口），6 行对批未分窗/并行窗/屏障窗。
- [x] 26.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 27.1 `app-tui-mouse-actions` `@req:r3337` 追加 `@transitions` 场景大纲（gutter 拖拽），6 行对未抓取/已抓取。
- [x] 27.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）。
- [x] 28.1 `test-provider-integration` `@req:r1823` 追加 `@transitions` 场景大纲（命令值解析），7 行对未缓存/已缓存成功/已缓存失败。
- [x] 28.2 门禁复跑全绿（strict 60/60，studio PASS，warning 保持 2）；首版 E4 trap state，补清空边后修复。
- [x] 29.1 本轮全 SKIP：剩余未成图能力（`agent-codemode`、`agent-todo`、`agent-tools`、`app-tui-commands`、`app-tui-design-playground`、`app-tui-mouse-actions`、`app-tui-preview`、`app-tui-trust`、`infra-otel`、`layer-architecture`、`test-hooks-wiring`、`test-provider-integration`）逐条复核后无 CONVERT 候选。
- [x] 29.2 连续两轮（第 29 轮）无可转规则，按 Goal 停条件宣布完成。

## 判定

| 候选 | 结论 | 理由 |
| --- | --- | --- |
| domain-security r73 | CONVERT | 正文可数出 6 个优先级步骤与守卫，代码逐级 return 对齐 |
| agent-goal r3318 | SKIP | 已有合格转移表 |
| infra-mcp r1453 | SKIP | 已有 `@flow` 且与正文一致 |

| domain-compaction r1408 | CONVERT | 正文给出 Case1 先于 Case2 与每回合一次 recovery，代码 `step_end.rs` 顺序与 `orchestrator.rs` 守卫对齐 |
| app-tui-input r1294 | CONVERT | 正文按忙碌/overlay/草稿/退出四级裁决，代码 `input_policy.rs` 与 `on_ctrl_c` 逐级对齐 |
| cli-entry r1391 | CONVERT | 正文给出确保/探测/版本裁决/替换/拉起顺序，代码 `ready_decision` 闭集映射与 `ensure_host_with_hooks` 对齐 |
| runtime-model-registry r3030 | CONVERT | 正文给出读取/重建/回落/thinking 顺序，代码 `ModelsParticipant` 与 `replace_registry` 对齐 |
| infra-otel r3068 | SKIP | 只规定 service.name 缺省取值，无状态推进 |
| infra-mcp r3294 | CONVERT | 正文显式建模三相位与 claim 获取/释放，`hub.rs` 相位转移对齐；取状态机 |
| app-tui-commands 忙碌斜杠准入 | SKIP | 是条件组合矩阵，无状态推进 |
| server-core r2932 | CONVERT | 正文给出订阅消失→宽限→驱逐与互斥重检，`host.rs` 守卫对齐；取状态机 |
| server-core r1786 | SKIP | 已有合格就绪阶段转换表且 Studio PASS |
| server-core r1808 | CONVERT | 正文给出收到要求→以更新 last_seq 重订→恢复事件流，`remote.rs` 分支对齐；取流程图 |
| server-core r1806 | SKIP | 已有合格订阅重放与再同步状态转换表且 Studio PASS |
| agent-runtime r1028 | CONVERT | 正文给出 abort 固定动作序列，`react/mod.rs` abort 实现对齐；取流程图 |
| agent-runtime r2905 | SKIP | 已有合格阶段转换矩阵且 Studio PASS |
| agent-runtime r1030 | CONVERT | 正文给出取消→停止 poll→drop stream→aborted，`react/mod.rs` 分支对齐；取流程图 |
| agent-runtime r1029 | SKIP | 正文只一句「每次提交装新 token」，无可数步骤 |
| agent-session r1073 | CONVERT | 正文给出 running→done/中断→投影分支，`bang_exec.rs` 与 `message.rs` 对齐；取流程图 |
| app-tui-host r1272 | CONVERT | 正文给出退避升级/归零与代际丢弃，`remote.rs` next_backoff 与 push_current 对齐；取流程图 |
| app-tui-host r1273 | CONVERT | 正文给出初始/重连宽限与通知条收尾，`link_grace.rs` 分支对齐；取状态机 |
| app-tui-host r1265 | CONVERT | 正文给出启动即订/续传/重订/退出关闭，`remote.rs` 水位与 detach 对齐；取流程图 |
| app-tui-host r1267 | CONVERT | 正文给出取消经 Host 转达并以已取消收尾，`effects/reload.rs` select 分支对齐；取流程图 |
| app-tui-bridge r1180 | CONVERT | 正文给出忙碌覆盖至 AgentEnd 且队列为空，`bridge/model.rs` settle 分支对齐；取状态机 |
| infra-fff-search r2980 | CONVERT | 正文给出惰性建立/复用/超时 partial，`tools/index.rs` IndexCache 对齐；取状态机 |
| agent-codemode r1195 | SKIP | 正文只一句隔离约束，无可数状态 |
| cli-print r49 | CONVERT | 正文给出 think 标签包裹与打断规则，`print.rs` ThinkBlockPhase 对齐；取状态机 |
| app-tui-commands r1197 | CONVERT | 正文给出 Exec 三类语义与穷举声明，`registry.rs` Exec 与 exec_class 对齐；取状态机 |
| agent-todo r1123 | CONVERT | 正文给出全量快照 append 与 leaf latest-wins，SDK `latest_agent_todo` 对齐；取状态机 |
| app-tui-commands r1190 | CONVERT | 正文给出 new/clone/name 解析与忙碌裁决，`commands.rs` SlashAllowances 对齐；取流程图 |
| infra-otel r1474 | CONVERT | 正文给出 Done/abort 两条收口与 ERROR/aborted 属性，`trace.rs` finalize 对齐；取状态机 |
| infra-otel r1478 | CONVERT | 正文给出 abort 与正常完成两种终态，`runtime/obs.rs` finish 按 StepEndReason 分支；取状态机 |
| app-tui-preview r2907 | CONVERT | 正文给出开槽/选中/关槽/重开与组合内解析限制，`host/mod.rs` 对齐；取状态机 |
| app-tui-mouse-actions r3336 | CONVERT | 正文给出闩回收阈值与清字段规则，`xylitol-tui/pointer.rs` 对齐；取状态机 |
| agent-tools r1151 | CONVERT | 正文给出 mcp 硬屏障与缺省 Barrier，`runtime/tool_batch.rs` classify/plan_windows 对齐；取流程图 |
| agent-tools r1148 | SKIP | 已有判定表大纲（等待上界裁决），属决策矩阵非转移 |
| agent-tools r1135 | SKIP | 正文只有一句取消要求，无可数状态 |
| app-tui-mouse-actions r3337 | CONVERT | 正文给出新 Down 与移出轨道复位 grab，`application_owned_runtime.rs` 对齐；取状态机 |
| test-provider-integration r1823 | CONVERT | 正文给出 ! 前缀命令限时执行与进程内缓存，config `resolver.rs` 对齐；取状态机 |
| layer-architecture r1535 | SKIP | 正文为单句单写者约束，代码依据是写锁而非状态推进 |
| layer-architecture r1531/r1532/r1533 | SKIP | 均为判定表形态，属决策矩阵 |
| test-hooks-wiring r1815/r1816 | SKIP | 已有判定表大纲（观察矩阵/取消矩阵），属决策矩阵 |
| app-tui-design-playground r1212/r1213 | SKIP | 单句约束与视觉槽位判定表，无状态推进 |
| app-tui-trust r3222/r3220/r3221 | SKIP | 三条大纲均为判定表形态，无状态推进 |
| agent-tools edit 校验 | SKIP | 四条并列拒绝条件是决策表形态，正文不是矩阵 |
| app-tui-transcript r1368 | SKIP | 已有可展开块折叠推进且 Studio PASS |
| cli-plugin-command r3362 | SKIP | 已有外部插件委派推进且 Studio PASS |
