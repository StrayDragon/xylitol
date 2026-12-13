# 降级图谱索引（root）

这些图已从 specs 删除；对应规则、GWT 与单测仍在原 spec 中。

| Spec | Req | Tag | 图 |
|---|---|---|---|
| agent-run-context | r3364 | flow | 请求上下文装配推进 |
| app-tui-ask | r3339 | flow | 问卷选择槽推进 |
| agent-goal | r3302 | flow | goal 与 loop tick 交互 |
| domain-compaction | r2971 | flow | 压缩后状态条目留存推进 |
| domain-compaction | r3341 | flow | compaction 通知后置位 |
| runtime-resource-discovery | r1762 | flow | 资源重载生命周期推进 |
| app-tui-session-tree | r1331 | flow | 会话树活树操作推进 |
| infra-observability | r1474 | state | 生成观测收口推进 |
| infra-observability | r1478 | state | 轮次终态推进 |
| domain-security | r3316 | decision_table | project 层注入 trust 门禁 |
| app-tui-transcript | r3323 | decision_table | 系统消息行呈现 |
| runtime-model-registry | r3015 | decision_table | 模型输出预算 |
| runtime-model-registry | r3030 | flow | 重载模型注册表推进 |
| app-tui-trust | r1374 | flow | TUI-trust决策推进 |
| app-tui-trust | r1376 | decision_table | 已信任工具执行判定 |
| app-tui-trust | r3223 | decision_table | trust 决策来源 |
| cli-plugin-command | r3362 | flow | 外部插件委派推进 |
| agent-todo | r1123 | state | 待办快照推进 |
| server-core | r2932 | state | 会话槽生命周期推进 |
| server-core | r3378 | flow | 续跑队列主机自消费 |
| server-core | r3063 | flow | serve stop |
| server-core | r3222 | decision_table | host trust 决策 |
| agent-hooks | r1011 | flow | hook瀑布链推进 |
| agent-workflow | r2946 | state | 容器阶段判定 |
| user-experience | r1838 | flow | 用户体验推进 |
| app-tui-host | r1267 | flow | 重载合作取消推进 |
| app-tui-host | r1273 | state | 连接宽限推进 |
| app-tui-commands | r1190 | flow | 会话生命周期命令推进 |
| agent-subagent | r3000 | flow | 子代理装配推进 |
| agent-runtime | r1028 | flow | 中止处理推进 |
| agent-runtime | r1030 | flow | 模型流中止推进 |
| infra-bash | r1496 | flow | 子进程生命周期推进 |
| infra-mcp | r3294 | state | 租约相位推进 |
| app-tui | r3338 | flow | 面板槽生命周期推进 |
