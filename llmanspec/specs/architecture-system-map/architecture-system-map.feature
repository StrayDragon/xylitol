# language: zh-CN
# purpose: "系统主体分层：客户端、Host、Agent、Infra、Protocol、Config、CLI 七个主体与入口装配的宏观连线。"

功能: architecture-system-map

  @req:r3384
  规则: 系统主体分层
    系统 须按客户端、Host、Agent、Infra、Protocol、Config、CLI 七个主体分层；入口 须先装配插件；主体之间 须经信封或端口边界交互。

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
        | 客户端 | 判断 | @req:r1265#订阅寿命推进 | client | 客户端：TUI 面与键/画/TTY | 已渲染 |
        | Host | 判断 | @req:r1808#再同步恢复推进 | host | Host：RPC/WS、会话槽、审批 | 已应答 |
        | Agent | 判断 | @req:r3382#单轮次主流程 | host | Agent：单轮次主干与能力下钻 | 轮次结束 |
        | Infra | 判断 | @req:r3388#Infra启动装配推进 | host | Infra：provider/MCP/LSP/DAP 等外设 | 已装配 |
        | Protocol | 判断 | @req:r3370#信封往返推进 | client/host | 协议：JSON-RPC 2.0 信封 | 信封往返 |
        | Config | 判断 | @req:r3311#注入器三层覆盖推进 | host | 配置：模型注册表与资源发现 | 已加载 |
        | CLI | 判断 | @req:r1391#本机Host确保推进 | client | CLI：入口、print、插件命令 | 已启动 |
        | 装配 | 顺序 | @req:r3314#插件装配推进 | host | 插件装配与分层约束 | 已装配 |
