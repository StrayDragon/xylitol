# language: zh-CN
# purpose: "系统分层图谱：L0 系统主体与入口装配的宏观连线，经 @nodes 引用下钻 L1 域级能力索引；每个域的 @nodes 节点说明挂载对应 capability 规格。"

功能: architecture-system-map

  @req:r3384
  规则: 系统主体分层
    系统 必须按客户端、Host、Agent、Infra、Protocol、Config、CLI 七个主体分层；入口 必须先装配插件；主体之间 必须经信封或端口边界交互；每个主体与平台装配域 必须有域级能力索引并下钻到对应能力规格。

    @flow
    场景大纲: 系统主体分层推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 装配 | 装配 | 有装配 |
        | 装配 | 启动 CLI | CLI | 已装配 |
        | CLI | 加载配置 | Config | 有配置 |
        | CLI | 成功 | [结束:成功] | CLI成功 |
        | CLI | 失败 | [结束:失败] | CLI失败 |
        | Config | 提供配置 | 客户端 | 已加载 |
        | Config | 成功 | [结束:成功] | 配置成功 |
        | Config | 失败 | [结束:失败] | 配置失败 |
        | 客户端 | 提交信封 | Host | 客户端发起 |
        | 客户端 | 渲染完成 | [结束:成功] | 已渲染 |
        | 客户端 | 成功 | [结束:成功] | 客户端成功 |
        | 客户端 | 失败 | [结束:失败] | 客户端失败 |
        | Host | 分发命令 | Agent | 命令可执行 |
        | Host | 下行事件 | 客户端 | 事件流 |
        | Host | 信封非法 | Protocol | 解析失败 |
        | Host | 成功 | [结束:成功] | Host成功 |
        | Host | 失败 | [结束:失败] | Host失败 |
        | Agent | 调用能力 | Infra | 需要外部能力 |
        | Agent | 产出事件 | Host | 轮次推进 |
        | Agent | 成功 | [结束:成功] | 轮次结束 |
        | Agent | 失败 | [结束:失败] | 轮次失败 |
        | Infra | 能力完成 | [结束:成功] | 已装配 |
        | Infra | 成功 | [结束:成功] | Infra成功 |
        | Infra | 失败 | [结束:失败] | Infra失败 |
        | Protocol | 错误应答 | 客户端 | 已解析 |
        | Protocol | 成功 | [结束:成功] | 信封成功 |
        | Protocol | 失败 | [结束:失败] | 信封失败 |

    @nodes
    场景大纲: 系统主体节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 客户端 | 判断 | @req:r3419 | client | 客户端：TUI 面与键/画/TTY | 已渲染 |
        | Host | 判断 | @req:r3420 | host | Host：RPC/WS、会话槽、问卷 | 已应答 |
        | Agent | 判断 | @req:r3421 | host | Agent：单轮次主干与能力下钻 | 轮次结束 |
        | Infra | 判断 | @req:r3422 | host | Infra：provider/MCP/LSP/DAP 等外设 | 已装配 |
        | Protocol | 判断 | @req:r3423 | client/host | 协议：JSON-RPC 2.0 信封 | 信封往返 |
        | Config | 判断 | @req:r3424 | host | 配置：模型注册表与资源发现 | 已加载 |
        | CLI | 判断 | @req:r3425 | client | CLI：入口、print、插件命令 | 已启动 |
        | 装配 | 顺序 | @req:r3426 | host | 平台装配：插件装配与分层约束 | 已装配 |

  @req:r3419
  规则: 客户端域能力索引
    客户端域能力索引：产品 TUI 面（app-tui）、宿主连接（app-tui-host）、输入与鼠标（app-tui-input、app-tui-mouse-actions）、转录与存储（app-tui-transcript、app-tui-storage、app-tui-bridge）、命令与会话树（app-tui-commands、app-tui-session-tree）、固定区与问卷信任（app-tui-fixed-zone、app-tui-ask、app-tui-trust）与预览体验（app-tui-preview、app-tui-design-playground、user-experience）。客户端 必须只承担面本地能力，其余能力交给 Host 经信封交互。

    @flow
    场景大纲: 客户端域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 启动客户端 | 宿主连接 | 客户端启动 |
        | 宿主连接 | 已连接 | 输入与鼠标 | 连接就绪 |
        | 宿主连接 | 未连接 | [结束] | 连接失败 |
        | 输入与鼠标 | 提交输入 | 转录与存储 | 收到提交 |
        | 转录与存储 | 事件到达 | 命令与会话树 | 有事件 |
        | 命令与会话树 | 打开会话 | 固定区与问卷 | 会话选中 |
        | 固定区与问卷 | 等待作答 | 预览与体验 | 有问卷 |
        | 预览与体验 | 渲染完成 | [结束] | 已渲染 |

    @nodes
    场景大纲: 客户端域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 宿主连接 | 流程 |  | client | 产品 TUI 面与宿主连接（app-tui、app-tui-host） | 连接就绪 |
        | 输入与鼠标 | 流程 |  | client | 输入面与指针入口（app-tui-input、app-tui-mouse-actions） | 输入已接收 |
        | 转录与存储 | 流程 |  | client | 转录面、事件翻译缝与本地存储（app-tui-transcript、app-tui-bridge、app-tui-storage） | 已落盘 |
        | 命令与会话树 | 流程 |  | client | 斜杠命令与会话树（app-tui-commands、app-tui-session-tree） | 会话可达 |
        | 固定区与问卷 | 流程 |  | client | 固定区、ask 问卷与信任选择器（app-tui-fixed-zone、app-tui-ask、app-tui-trust） | 已呈现 |
        | 预览与体验 | 流程 |  | client | 设计预览、色板与体验引导（app-tui-preview、app-tui-design-playground、user-experience） | 已渲染 |

  @req:r3420
  规则: Host 域能力索引
    Host 域能力索引：Host运行时（server-core）、工作区上下文（workspace-context）、信任门禁与权限终裁（domain-security）。Host 必须经 JSON-RPC 2.0 信封暴露入口，并在会话绑定后完成工作区上下文注入与信任、权限裁决。

    @flow
    场景大纲: Host 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 启动 Host | Host运行时 | 启动就绪 |
        | Host运行时 | 绑定工作区 | 工作区上下文 | 会话请求 |
        | 工作区上下文 | 准入检查 | 信任门禁与权限终裁 | 工作区附加 |
        | 信任门禁与权限终裁 | 允许 | [结束] | 已信任 |
        | 信任门禁与权限终裁 | 拒绝 | [结束] | 未信任 |

    @nodes
    场景大纲: Host 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | Host运行时 | 流程 |  | host | Host 生命周期、RPC/WS 与工作区绑定（server-core） | 入口可用 |
        | 工作区上下文 | 流程 |  | host | 多工作区声明与按需上下文注入（workspace-context） | 上下文注入 |
        | 信任门禁与权限终裁 | 流程 |  | host | 信任解析、权限门控与审计（domain-security） | 裁决完成 |

  @req:r3421
  规则: Agent 域能力索引
    Agent 域能力索引：单轮次核心主干（agent-core）、会话与存储（agent-session、agent-session-store）、提示与投影（agent-prompt、agent-llm-projection、agent-run-context）、运行时循环（agent-runtime）、工具执行（agent-tools、agent-codemode）、待办与工作流（agent-todo、agent-workflow）、目标与子代理（agent-goal、agent-subagent）及钩子与压缩（agent-hooks、domain-compaction）。Agent 域必须以会话为聚合根、轮次为提交边界，能力经事件流返回客户端。

    @flow
    场景大纲: Agent 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 提交输入 | 会话与存储 | 有输入 |
        | 会话与存储 | 会话就绪 | 提示与投影 | 会话可用 |
        | 提示与投影 | 投影完成 | 核心主干 | 已投影 |
        | 核心主干 | 成功 | 运行时循环 | 轮次完成 |
        | 核心主干 | 失败 | [结束] | 轮次失败 |
        | 运行时循环 | 工具调用 | 工具执行 | 有工具调用 |
        | 工具执行 | 工具批完成 | 待办与工作流 | 批结束 |
        | 待办与工作流 | 任务推进 | 目标与子代理 | 有任务 |
        | 目标与子代理 | 目标确认 | 钩子与压缩 | 有目标 |
        | 钩子与压缩 | 收尾完成 | [结束] | 轮次收尾 |

    @nodes
    场景大纲: Agent 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 会话与存储 | 流程 |  | host | 会话生命周期与持久化（agent-session、agent-session-store） | 会话就绪 |
        | 提示与投影 | 流程 |  | host | 系统提示、上下文与消息投影（agent-prompt、agent-llm-projection、agent-run-context） | 投影完成 |
        | 核心主干 | 流程 | @req:r3382#单轮次主流程 | host | 编码代理单轮次主干（agent-core） | 轮次结束 |
        | 运行时循环 | 流程 |  | host | ReAct 运行时与轮次循环（agent-runtime） | 循环推进 |
        | 工具执行 | 流程 |  | host | 工具分发与 codemode 暴露（agent-tools、agent-codemode） | 工具批完成 |
        | 待办与工作流 | 流程 |  | host | 会话待办与工作流引擎（agent-todo、agent-workflow） | 任务推进 |
        | 目标与子代理 | 流程 |  | host | 会话目标与只读子代理（agent-goal、agent-subagent） | 目标确认 |
        | 钩子与压缩 | 流程 |  | host | 生命周期钩子与上下文压缩（agent-hooks、domain-compaction） | 已收尾 |

  @req:r3422
  规则: Infra 域能力索引
    Infra 域能力索引：启动装配（infra-core）、诊断计时（infra-diagnostics）、观测管线（infra-observability）、Bash/进程（infra-bash）、MCP 与插件（infra-mcp、infra-plugin）、Provider（infra-provider）、Fff检索（infra-fff-search）、LSP/DAP（infra-lsp）与剪贴板（infra-clipboard）。MCP、LSP/DAP 与外进程插件在未配置时必须零装配，不得启动对应外进程。

    @flow
    场景大纲: Infra 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 开始装配 | 启动装配 | 配置已加载 |
        | 启动装配 | 成功 | Bash/进程 | 装配完成 |
        | 启动装配 | 失败 | [结束] | 装配失败 |
        | Bash/进程 | 工具注册 | MCP 与插件 | 已注册 |
        | MCP 与插件 | 配置存在 | Provider | 已装配 |
        | MCP 与插件 | 未配置 | Provider | 跳过 |
        | Provider | 装配完成 | Fff检索 | 已装配 |
        | Fff检索 | 开启 | LSP/DAP | 功能开启 |
        | Fff检索 | 关闭 | LSP/DAP | 跳过 |
        | LSP/DAP | 配置存在 | 诊断与观测 | 已装配 |
        | LSP/DAP | 未配置 | 诊断与观测 | 跳过 |
        | 诊断与观测 | 计时输出 | 剪贴板 | 已诊断 |
        | 剪贴板 | 就绪 | [结束] | 已完成 |

    @nodes
    场景大纲: Infra 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 启动装配 | 流程 | @req:r3388#Infra启动装配推进 | host | 基础设施装配（infra-core） | 已装配 |
        | Bash/进程 | 流程 |  | host | bash 与子进程（infra-bash） | 已执行 |
        | MCP 与插件 | 流程 |  | host | MCP 客户端与外进程插件（infra-mcp、infra-plugin） | 已装配 |
        | Provider | 流程 |  | host | Provider 装配与流终态（infra-provider） | 已装配 |
        | Fff检索 | 流程 |  | host | fff 索引与检索工具（infra-fff-search） | 已索引 |
        | LSP/DAP | 流程 |  | host | LSP/DAP 后端相位（infra-lsp） | 已就绪 |
        | 诊断与观测 | 流程 |  | host | 启动计时诊断与观测管线（infra-diagnostics、infra-observability） | 已诊断 |
        | 剪贴板 | 流程 |  | host | 剪贴板与图片载荷（infra-clipboard） | 已就绪 |

  @req:r3423
  规则: Protocol 域能力索引
    Protocol 域能力索引：JSON-RPC 2.0 信封与方法表（protocol-app）、命令与事件词表（protocol-app）、订阅与分发（protocol-app）。线协议不得镜像厂商事件，跨端必须经统一信封往返。

    @flow
    场景大纲: Protocol 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 建立连接 | 信封与方法表 | 客户端发起 |
        | 信封与方法表 | 握手完成 | 命令与事件 | 版本匹配 |
        | 信封与方法表 | 版本不符 | [结束] | 握手失败 |
        | 命令与事件 | 命令发出 | 订阅与分发 | 有命令 |
        | 订阅与分发 | 事件回流 | [结束] | 已应答 |

    @nodes
    场景大纲: Protocol 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 信封与方法表 | 流程 |  | client/host | JSON-RPC 2.0 信封、握手与统一方法表（protocol-app） | 信封往返 |
        | 命令与事件 | 流程 |  | client/host | Command/Event 词表与会话命令（protocol-app） | 词表生效 |
        | 订阅与分发 | 流程 |  | client/host | 订阅、队列命令与分发归属（protocol-app） | 已分发 |

  @req:r3424
  规则: Config 域能力索引
    Config 域能力索引：分层配置（runtime-config）、模型注册表（runtime-model-registry）与资源发现（runtime-resource-discovery）。配置必须按 global → project → --config 深合并。

    @flow
    场景大纲: Config 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 加载配置 | 配置加载 | 找到配置 |
        | 配置加载 | 加载成功 | 模型注册表 | 校验通过 |
        | 配置加载 | 加载失败 | [结束] | 校验失败 |
        | 模型注册表 | 模型就绪 | 资源发现 | 已解析 |
        | 资源发现 | 发现完成 | [结束] | 已发现 |

    @nodes
    场景大纲: Config 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 配置加载 | 流程 |  | host | 分层加载与配置节注册（runtime-config） | 已加载 |
        | 模型注册表 | 流程 |  | host | provider 注册与模型解析（runtime-model-registry） | 已解析 |
        | 资源发现 | 流程 |  | host | skills、themes 与 AGENTS.md 发现（runtime-resource-discovery） | 已发现 |

  @req:r3425
  规则: CLI 域能力索引
    CLI 域能力索引：统一入口（cli-entry）、Print 非交互输出（cli-print）与外部插件命令委派（cli-plugin-command）。

    @flow
    场景大纲: CLI 域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 解析参数 | 统一入口 | 有参数 |
        | 统一入口 | 交互面 | [结束] | 默认 TUI |
        | 统一入口 | 非交互 | Print 输出 | print 模式 |
        | 统一入口 | 委派插件 | 插件命令委派 | 插件命令 |
        | Print 输出 | 完成 | [结束] | 已输出 |
        | 插件命令委派 | 完成 | [结束] | 已委派 |

    @nodes
    场景大纲: CLI 域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 统一入口 | 流程 |  | client | 入口、profile 与 Host 确保（cli-entry） | 已启动 |
        | Print 输出 | 流程 |  | client | 非交互流式输出与渲染（cli-print） | 已输出 |
        | 插件命令委派 | 流程 |  | client | 外部插件发现与命令委派（cli-plugin-command） | 已委派 |

  @req:r3426
  规则: 平台装配域能力索引
    平台装配域能力索引：插件装配与分层（layer-architecture）、BDD 场景绑定（test-bdd、test-standards）、测试假件与隔离（test-fake-provider、test-infra）、钩子与 Provider 集成（test-hooks-wiring、test-provider-integration）与质量门禁（test-qa-gate）。平台域不得承载业务主干，必须为系统装配与验收提供稳定边界。

    @flow
    场景大纲: 平台装配域推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 装配开始 | 插件装配与分层 | 有装配 |
        | 插件装配与分层 | 装配完成 | BDD 场景绑定 | 已装配 |
        | BDD 场景绑定 | 绑定完成 | 测试假件与隔离 | 已绑定 |
        | 测试假件与隔离 | 假件就绪 | 钩子与 Provider 集成 | 已就绪 |
        | 钩子与 Provider 集成 | 集成通过 | 质量门禁 | 已通过 |
        | 质量门禁 | 门禁通过 | [结束] | 全量通过 |
        | 质量门禁 | 门禁失败 | [结束] | 有失败 |

    @nodes
    场景大纲: 平台装配域节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 插件装配与分层 | 流程 |  | host | 分层与插件装配（layer-architecture） | 已装配 |
        | BDD 场景绑定 | 流程 |  | host | BDD 绑定与测试标准（test-bdd、test-standards） | 已绑定 |
        | 测试假件与隔离 | 流程 |  | host | Fake provider 与测试隔离（test-fake-provider、test-infra） | 已就绪 |
        | 钩子与 Provider 集成 | 流程 |  | host | 钩子接线与 Provider 集成（test-hooks-wiring、test-provider-integration） | 已通过 |
        | 质量门禁 | 流程 |  | host | 统一 qa 与 TUI E2E 入口（test-qa-gate） | 门禁完成 |
