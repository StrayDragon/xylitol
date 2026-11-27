---
depends_on: []
title: 把可成图的规格落成流程图与状态机
branch: sdd/c3366-add-structure-specs-as-graphs
base_branch: main
base_sha: 8fd267c5e09a7a3b2fd5f9fabfde7612b89dc29f
---

## Why

Studio 需要可解析的流程图与状态机才能单步推演规格。当前 `llmanspec/specs/` 中多数能力只有规则墙，
`llman-sdd studio validate --specs` 只能渲染已带 `@flow` / `@transitions` 的规则。

本 change 按能力逐条把「能画成图」的规则落成表格场景，一轮一条规则；不改变既有需求语义。

## What Changes

- `domain-security` 的 `@req:r73`（信任解析管线）追加 `@flow` 流程图场景，覆盖正文 6 个优先级步骤。
- `domain-compaction` 的 `@req:r1408`（overflow 识别、一次 recovery 与分流）追加 `@flow` 流程图场景，覆盖 overflow Case1 先于 threshold Case2。
- `app-tui-input` 的 `@req:r1294`（取消键裁决）追加 `@flow` 流程图场景，覆盖忙碌/overlay/草稿/退出四级分流。
- `cli-entry` 的 `@req:r1391`（tui-ensure-host）追加 `@flow` 流程图场景，覆盖确保目标判定到就绪 attach 的推进。
- `runtime-model-registry` 的 `@req:r3030`（reload-rebuilds-registry）追加 `@flow` 流程图场景，覆盖重载重建与回落。
- `infra-mcp` 的 `@req:r3294`（mcp-host-resource-lease）追加 `@transitions` 状态机场景，覆盖 Leased / IdleGrace / Closed 三相位。
- `server-core` 的 `@req:r2932`（会话槽释放）追加 `@transitions` 状态机场景，覆盖占用 / 宽限 / 驱逐。
- `server-core` 的 `@req:r1808`（resync 流程）追加 `@flow` 流程图场景，覆盖再同步恢复推进。
- `agent-runtime` 的 `@req:r1028`（abort-queue-semantics）追加 `@flow` 流程图场景，覆盖中止动作序列。
- `agent-runtime` 的 `@req:r1030`（abort-cancels-provider-stream）追加 `@flow` 流程图场景，覆盖模型流中止。
- `agent-session` 的 `@req:r1073`（bash-run-lifecycle-projection）追加 `@flow` 流程图场景，覆盖 bang 条目 running/done/中断投影。
- `app-tui-host` 的 `@req:r1272`（attach-reconnect-backoff-generation）追加 `@flow` 流程图场景，覆盖重连退避升级与归零。
- `app-tui-host` 的 `@req:r1273`（attach-reconnect-grace-ux）追加 `@transitions` 状态机场景，覆盖连接宽限与通知条收尾。
- `app-tui-host` 的 `@req:r1265`（attach-mux-session-lifetime）追加 `@flow` 流程图场景，覆盖订阅寿命与续传重订。
- `app-tui-host` 的 `@req:r1267`（attach-reload-cooperative-cancel）追加 `@flow` 流程图场景，覆盖重载合作取消。
- `app-tui-bridge` 的 `@req:r1180`（agent-loop-lifecycle）追加 `@transitions` 状态机场景，覆盖忙碌相位推进。
- `infra-fff-search` 的 `@req:r2980`（fff-index-lifecycle）追加 `@transitions` 状态机场景，覆盖索引相位推进。
- `cli-print` 的 `@req:r49`（thinking-to-stderr）追加 `@transitions` 状态机场景，覆盖思考块相位推进。
- `app-tui-commands` 的 `@req:r1197`（command-execution-class）追加 `@transitions` 状态机场景，覆盖命令执行类分流。
- `agent-todo` 的 `@req:r1123`（custom-agent-todo-latest-wins）追加 `@transitions` 状态机场景，覆盖待办快照推进。
- `app-tui-commands` 的 `@req:r1190`（slash-session-lifecycle）追加 `@flow` 流程图场景，覆盖会话生命周期命令推进。
- `infra-otel` 的 `@req:r1474`（otel-generation-abort-finalize）追加 `@transitions` 状态机场景，覆盖生成观测收口。
- `infra-otel` 的 `@req:r1478`（otel-turn-terminal-status）追加 `@transitions` 状态机场景，覆盖回合终态推进。
- `app-tui-preview` 的 `@req:r2907`（designing-scene-slot）追加 `@transitions` 状态机场景，覆盖场景槽开合。
- `app-tui-mouse-actions` 的 `@req:r3336`（pointer-capture-reclaim）追加 `@transitions` 状态机场景，覆盖指针捕获闩推进。
- `agent-tools` 的 `@req:r1151`（dynamic-tool-mcp-hard-barrier）追加 `@flow` 流程图场景，覆盖工具批窗口推进。
- `app-tui-mouse-actions` 的 `@req:r3337`（gutter-drag-reset）追加 `@transitions` 状态机场景，覆盖 gutter 拖拽推进。
- `test-provider-integration` 的 `@req:r1823`（shell-command-execution）追加 `@transitions` 状态机场景，覆盖命令值解析推进。
- 规则正文保持原样，只追加表格场景；不改应用代码。

## Capabilities

| capability | req | 选型 | 依据 |
| --- | --- | --- | --- |
| domain-security | r73 | `@flow` 流程图 | 正文给出 6 步固定优先级与逐级回退，每级有守卫；不是可来回的稳态 |
| domain-compaction | r1408 | `@flow` 流程图 | 正文给出回合收尾 Case1/Case2 顺序与一次性 recovery，守卫可对代码 |
| app-tui-input | r1294 | `@flow` 流程图 | 正文按忙碌/overlay/草稿/退出四级顺序裁决 Esc 与 Ctrl+C |
| cli-entry | r1391 | `@flow` 流程图 | 正文给出确保/探测/版本裁决/替换/拉起/就绪的顺序推进 |
| runtime-model-registry | r3030 | `@flow` 流程图 | 正文给出读取配置/重建/回落默认或首个/thinking 回落的顺序 |
| infra-mcp | r3294 | `@transitions` 状态机 | 正文显式建模三相位且 Closed 为终态，是可来回的稳态 |
| server-core | r2932 | `@transitions` 状态机 | 正文给出订阅消失/宽限/驱逐生命周期，驱逐为终态 |
| server-core | r1808 | `@flow` 流程图 | 正文给出收到要求→重订→恢复事件流的顺序推进 |
| agent-runtime | r1028 | `@flow` 流程图 | 正文给出投递→取消→清 steer→保留 follow_up 的动作序列 |
| agent-runtime | r1030 | `@flow` 流程图 | 正文给出取消→停止 poll→drop stream→aborted 的顺序 |
| agent-session | r1073 | `@flow` 流程图 | 正文给出 running→done/中断→投影的条目推进 |
| app-tui-host | r1272 | `@flow` 流程图 | 正文给出退避升级/归零与代际丢弃的重连循环 |
| app-tui-host | r1273 | `@transitions` 状态机 | 正文给出宽限内静默与超宽限提示，断开/恢复可来回 |
| app-tui-host | r1265 | `@flow` 流程图 | 正文给出启动即订→续传→重订→退出关闭的订阅寿命 |
| app-tui-host | r1267 | `@flow` 流程图 | 正文给出取消经 Host 转达并以已取消收尾 |
| app-tui-bridge | r1180 | `@transitions` 状态机 | 正文给出忙碌覆盖至 AgentEnd 且队列为空，忙碌/空闲可来回 |
| infra-fff-search | r2980 | `@transitions` 状态机 | 正文给出惰性建立、复用与超时 partial，相位可来回 |
| cli-print | r49 | `@transitions` 状态机 | 正文给出 think 标签包裹、打断与跨片闭合规则 |
| app-tui-commands | r1197 | `@transitions` 状态机 | 正文给出 Exec 三类语义与穷举声明 |
| agent-todo | r1123 | `@transitions` 状态机 | 正文给出全量快照 append 与 leaf latest-wins |
| app-tui-commands | r1190 | `@flow` 流程图 | 正文给出 new/clone/name 解析与忙碌裁决 |
| infra-otel | r1474 | `@transitions` 状态机 | 正文给出 Done/abort 两条收口与 ERROR/aborted 属性 |
| infra-otel | r1478 | `@transitions` 状态机 | 正文给出 abort 与正常完成两种终态 |
| app-tui-preview | r2907 | `@transitions` 状态机 | 正文给出开槽/选中/关槽/重开与组合内解析限制 |
| app-tui-mouse-actions | r3336 | `@transitions` 状态机 | 正文给出闩回收阈值与清字段规则 |
| agent-tools | r1151 | `@flow` 流程图 | 正文给出 mcp 硬屏障与缺省 Barrier |
| app-tui-mouse-actions | r3337 | `@transitions` 状态机 | 正文给出新 Down 与移出轨道复位 grab |
| test-provider-integration | r1823 | `@transitions` 状态机 | 正文给出 ! 前缀命令限时执行与进程内缓存 |

## 已 SKIP 候选

| capability | req | 原因 |
| --- | --- | --- |
| agent-goal | r3318 | 正文已写出完整转移表且 Studio 嗅探 PASS，无需追加 |
| infra-mcp | r1453 | 已有 `@flow` 工具表冻结生命周期，且与正文一致 |

## Impact

- 只改 `llmanspec/specs/domain-security/domain-security.feature` 的追加场景。
- 不新增 BDD step、不改 `tests/bdd`；新场景大纲沿用正文既有守卫与裁决措辞。

## Further Notes

守卫取自正文原词（显式 CLI 覆盖 / 无 trust 所需输入 / 持久 store 命中 / has_ui / 用户确认 / 回退 deny）。
代码对照：`crates/xylitol-runtime/src/trust/resolve.rs` 的 `resolve_project_trusted`。

## 收口

第 29 轮复核剩余 12 个未成图能力，无 CONVERT 候选；按 Goal 停条件宣布完成。已完成 CONVERT 的规则共 22 条，Studio 全部 PASS。

## 守卫列合并写法清理

全量扫描 `llmanspec/specs/*/*.feature` 中 `@transitions`/`@flow` 表的守卫列（`guard`/`守卫`），按分隔符 `或`、`/`、`、`、`, `、`，`、`and`、`||`、`&&` 命中 17 处。逐条对照正文判定：

- 真并列条件 9 处，已拆成单值守卫：`cli-entry` r1391（2 处）、`agent-runtime` r1028、`agent-session` r1073（2 处）、`app-tui-host` r1267、`app-tui-input`、`app-tui-mouse-actions` r3336、`domain-compaction` r1408、`server-core` r2932、`test-provider-integration` r1823。
- 无害字面量 6 处，保留不动：`agent-session` 的「bash_id 与 command 已记录」是「与」连接两个已记录字段；`app-tui-host` 与 `server-core` 的 `session/resync_required` 是事件名路径；`cli-print` 三处的 `</think>` 是标签字面量。

工具缺口已反馈：https://github.com/StrayDragon/llman-sdd/issues/13（守卫列并列条件合并时门禁静默放过，无 WARNING/ERROR）。
