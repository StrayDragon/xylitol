# language: zh-CN
# purpose: "基础设施主体：provider、MCP、LSP/DAP、bash/进程、fff 检索、观测与外进程插件装配。"

功能: infra-core

  @req:r3388
  规则: Infra主体推进
    基础设施 须按观测、Bash/进程、MCP、Provider、Fff 检索、LSP/DAP、外进程插件与诊断推进。

    @flow
    场景大纲: Infra启动装配推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | [开始] | 装配配置 | 观测 | 配置已加载 |
        | 观测 | 装配完成 | Bash/进程 | 观测已装配 |
        | 观测 | 装配失败 | [结束:失败] | 观测启动失败 |
        | Bash/进程 | 工具注册 | MCP | bash 已注册 |
        | MCP | 配置存在 | Provider | MCP 已装配 |
        | MCP | 未配置 | Provider | 跳过 MCP |
        | MCP | 租约冲突 | [结束:失败] | 租约冲突 |
        | Provider | 装配完成 | Fff检索 | provider 已装配 |
        | Provider | 不可用 | [结束:失败] | 无凭据 |
        | Fff检索 | feature 开启 | LSP/DAP | fff 已装配 |
        | Fff检索 | feature 关闭 | LSP/DAP | 跳过 fff |
        | LSP/DAP | 配置存在 | 外进程插件 | LSP/DAP 已装配 |
        | LSP/DAP | 未配置 | 外进程插件 | 跳过 LSP/DAP |
        | LSP/DAP | 后端失败 | [结束:失败] | 启动失败 |
        | 外进程插件 | 有启用插件 | 诊断 | 插件已加载 |
        | 外进程插件 | 无启用插件 | 诊断 | 跳过外部插件 |
        | 外进程插件 | 已停用 | 诊断 | 停用覆盖批准 |
        | 诊断 | 计时输出 | [结束:成功] | 已诊断 |

    @nodes
    场景大纲: Infra主体节点

      例子:
        | 节点 | 类型 | 引用 | 执行方 | 人类说明 | 完成标准 |
        | 观测 | 判断 | @req:r3003#观测后端装配推进 | host | 观测装配与 otel | 已装配 |
        | Bash/进程 | 顺序 | @req:r3351#bash执行结局流程 | host | bash 与子进程 | 已执行 |
        | MCP | 判断 | @req:r1453#工具表冻结生命周期 | host | MCP 工具表与租约 | 已冻结 |
        | Provider | 判断 | @req:r3308#chunk流终态推进 | host | 厂商方言与流终态 | 已终态 |
        | Fff检索 | 判断 | @req:r2980#索引相位推进 | host | fff 索引 | 已索引 |
        | LSP/DAP | 判断 | @req:r3348#LSP后端相位转移 | host | LSP/DAP 后端相位 | 已就绪 |
        | 外进程插件 | 判断 | @req:r3377#"mcp 声明注册状态转换表" | host | 外进程插件注册与声明 | 已注册 |
