# 能力速查索引

系统级能力与核心边界以以下规格为准，本表只作能力域速查，不承载图谱结构：

- **L0/L1 系统域图**：[architecture-system-map.feature](architecture-system-map/architecture-system-map.feature) — L0 系统主体节点经 `@nodes` 的 `引用` 下钻 L1 域图，L1 节点说明挂载对应 capability 规格。
- **核心后端主流程**：[agent-core.feature](agent-core/agent-core.feature) — 客户端无关的单轮次主干概览。
- **SDK 与适配边界**：[architecture-core-boundary.feature](architecture-core-boundary/architecture-core-boundary.feature) — 长期不变量、客户端/外部变量分层与变化落点裁决（TUI/client 域不进入 core 主图）。

| 能力域 | Spec | 标题 | 说明 |
|---|---|---|---|
| agent-prompt | `agent-prompt` | 提示主体推进 | 系统提示 须按系统装配、skills、context 注入、热应用与工具指南推进 |
| agent-goal | `agent-goal` | 目标主体推进 | 会话目标 须按事实、evaluator、续跑、loop 交互与状态转移推进 |
| runtime-config | `runtime-config` | Config主体推进 | 配置 须按默认值、注入器、模型注册表、资源发现与诊断推进 |
| agent-tools | `agent-tools` | 工具主体推进 | 工具系统 须按工具 trait、内置工具、文件工具、bash、grep/find、MCP 工具、codemode、并发类与超时推进 |
| domain-compaction | `domain-compaction` | 压缩主体推进 | 上下文压缩 须按 token 估算、触发、摘要、切点、overflow、force/auto 与 stale 防抖推进 |
| agent-llm-projection | `agent-llm-projection` | 投影主体推进 | 会话消息 须按词表、映射与上下文提醒投影推进 |
| domain-security | `domain-security` | 信任主体推进 | 信任与安全 须按信任解析、TUI trust 决策、权限检查、凭据剥离、审计与信任持久化推进 |
| agent-codemode | `agent-codemode` | Codemode主体推进 | codemode 须按暴露/catalog、交集、声明预算、嵌套 dispatch、Wasmtime 限额与零装配推进 |
| app-tui-transcript | `app-tui-transcript` | 转录主体推进 | 转录面 须按 scrollback、preview、折叠、工具轨、diff、activity cluster、压缩块与待办块推进 |
| agent-todo | `agent-todo` | 待办主体推进 | 待办 须按领域模型、latest-wins、工具语义、状态栏投影与压缩保留推进 |
| agent-session | `agent-session` | 会话主体推进 | Agent 会话 须按会话生命周期、轮次事件、模型切换、thinking 级别、abort、上下文用量、prompt 构造与 store 端口推进 |
| app-tui-fixed-zone | `app-tui-fixed-zone` | 固定区主体推进 | 固定区 须按停靠、状态栏、待办栏、折叠与输入条推进 |
| server-core | `server-core` | Host主体推进 | Host 须按生命周期、RPC 入口、会话槽、问卷、WS/journal、工作区绑定与信任推进 |
| agent-hooks | `agent-hooks` | 钩子主体推进 | 钩子 须按分发器、配置、事件、匹配/动作与超时推进 |
| agent-workflow | `agent-workflow` | 工作流主体推进 | 工作流 须按中间件、工具与嵌套推进 |
| agent-session-store | `agent-session-store` | 会话存储主体推进 | 会话存储 须按追加日志、条目类型、CRUD、会话树、fork、导出/导入、写锁与分页推进 |
| protocol-app | `protocol-app` | Protocol主体推进 | 线协议 须按信封、命令、事件、分发、订阅、队列与问卷推进 |
| agent-core | `agent-core` | 核心能力推进 | 编码代理核心能力 须按输入装配、轮次推进、模型投影、工具执行、待办投影、工作流推进、子代理委派、钩子、目标、收尾与会话持久化推进 |
| app-tui-host | `app-tui-host` | Host连接主体推进 | 产品 TUI 的 Host 连接 须按 attach 握手、订阅寿命、重载合作取消、重连退避与连接宽限推进 |
| cli-entry | `cli-entry` | CLI主体推进 | CLI 须按入口、配置、Host 确保、Print 与插件命令推进 |
| app-tui-input | `app-tui-input` | 输入主体推进 | 输入面 须按键位、鼠标槽行动作、ask 问卷、编辑器、队列上行、斜杠命令与取消键推进 |
| app-tui-commands | `app-tui-commands` | 命令主体推进 | 斜杠命令 须按命令解析、分发、生命周期、忙碌策略与扩展命令推进 |
| agent-subagent | `agent-subagent` | 子代理主体推进 | 子代理 须按零装配与配置后注册推进 |
| agent-runtime | `agent-runtime` | 运行时主体推进 | ReAct 运行时 须按会话信箱、轮次循环、模型流、工具批、steer/follow-up、abort、收束/压缩与事件边界推进 |
| infra-mcp | `infra-mcp` | MCP主体推进 | MCP 须按连接、发现、工具表冻结、租约与授权推进 |
| app-tui | `app-tui` | 客户端主体推进 | 产品 TUI 面 须按 Host 连接、输入、转录、命令、会话树、固定区、体验、桥缝与信任推进 |
