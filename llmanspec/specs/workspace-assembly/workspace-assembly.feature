# language: zh-CN
# purpose: 装配官方插件时未配置的 MCP 与 hooks 不连外进程，跨端走 JSON-RPC 2.0 信封。
@flow
功能: workspace-assembly
# scope-note: 不写会话实例化、hooks 改走事件总线、热路径耗时。叶子插件经装配适配层使用 rutis-bridge 不在本文件范围。不钉 crate 路径与类型名。未配置 MCP、信封宣告、无会话跑一轮 与既有 capability 同观察点，本文件从装配视角再锁。

  @req:r2910
  规则: 仅装配适配层依赖 rutis
    执行权威、官方插件、产品端不得直接依赖 rutis。直接依赖 rutis 的 crate 必须是 plugin-sdk 或 kernel；直接依赖 rutis-loader 的 crate 必须是 kernel。todo / workflow 能力 须各自为独立官方插件，核心 tools 插件 只提供 read / write / edit / bash / grep / find / ls；插件之间 不得以 crate 依赖通信。
    场景: 扫描工作区仅装配适配层声明 rutis
      当 扫描工作区各包对 rutis 的 Cargo 依赖
      那么 仅装配适配层声明了 rutis

  @req:r2911
  规则: 未配置 MCP 时不注册工具
    配置里没有 mcp 服务器或列表为空时，装配不得向工具集注册 mcp 前缀工具。
    场景: 空 mcp 列表不含 mcp 前缀工具
      假如 产品以 Print 面启动
      当 查询装配后的 ToolSet
      那么 装配不含 mcp 前缀工具

  @req:r2912
  规则: 未配置 hooks 时不启动脚本进程
    hooks 配置为空时，分发工具调用不得启动 hook 进程，结果必须为允许。
    场景: 空 hooks 分发结果为允许
      当 以空 hooks 配置分发工具调用
      那么 分发器为空且结果为允许

  @req:r2913
  规则: 产品端与 Host 之间走信封
    产品端与 Host 之间必须走 JSON-RPC 2.0 文本信封。host.describe 必须宣告 jsonrpc 格式。不得把这一通道换成 rutis-bridge。
    场景: host.describe 宣告 jsonrpc
      当 服务端在空闲端口上启动
      那么 host.describe 的 result 携带 wire 格式集合且含 jsonrpc

  @req:r2914
  规则: ReAct 循环留在执行权威
    执行权威 须为每会话一个会话 actor（SessionActor），经有界命令信箱按序消费提交；ReAct 循环必须留在执行权威，并作为不可经 loader rows 替换的核心插件。不得做成可卸的官方插件。未绑定 session 时，无工具 agent 必须仍能跑完一轮并出现 AgentEnd。
    场景: 无会话无工具仍跑完一轮
      假如 未注册 should_stop_after_step 的无工具 agent
      当 运行 AgentRuntime
      那么 正常出现 AgentEnd 且恰好一轮 StepStart
  @req:r2916
  规则: 根包只选 profile
    产品根包必须只负责 argv 与 profile 选择。occupancy 的 Host 装配必须在 kernel；需要同时碰到产品 TUI 客户端与 Host 的测试胶水 必须留在测试树，不得作为根包产品组合根。kernel 不得依赖产品 TUI。由 crate 图与层门禁覆盖，不得单独扩 BDD step。

  @req:r3004
  规则: 启动自检超时说明缺失依赖
    Kernel 启动自检等待 Pending / Loading 插件超时时，须用 loader 的等待信息说明每个未就绪 row 缺哪个服务及原因（无 provider、未启用、provider 未运行等）；无等待信息时 回落为插件名与状态列表。诊断 须只读，不得改变启动成功路径。
    场景: 启动自检超时报告缺失服务
      当 构造等待缺失服务的启动自检超时
      那么 错误文案含服务名与缺失原因

  @req:r3260
  规则: codemode-plugin-assembly
    codemode 为官方可替换插件；未配置或 enabled=false 时 不得注册 run_code/中间件/catalog；配置启用时 须经 kernel 装配并注入 catalog/dispatch。由装配单测覆盖，不扩 BDD step。

  @req:r3314
  规则: context-inject-default-assembly
    context-inject 插件 必须 默认装配（未配置也装配，内置 drift 注入器）；不得 因未配置而跳过。

  场景大纲: 插件装配推进
    假如 插件处于 <from>，插件类别为 <kind>
    当 执行 <event>
    那么 插件进入 <to>

    例子:
      | from     | kind   | event        | to          |
      | 未装配   | MCP    | 配置为空     | 已跳过      |
      | 未装配   | MCP    | 配置有服务   | 已装配      |
      | 未装配   | hooks  | 脚本配置为空 | 已跳过      |
      | 未装配   | hooks  | 配置有脚本   | 已装配      |
      | 未装配   | codemode | 插件未启用 | 已跳过      |
      | 未装配   | codemode | 配置启用   | 已装配      |
      | 已装配   | MCP    | 停用配置     | 已停用      |
      | 已装配   | hooks  | 停用脚本配置 | 已停用      |
      | 已装配   | codemode | 关闭开关   | 已停用      |
      | 已跳过   | codemode | 配置启用     | 已装配      |
      | 已停用   | MCP    | 重新配置MCP  | 未装配      |
      | 已停用   | hooks  | 重新配置hooks | 未装配     |
      | 已停用   | codemode | 重新配置codemode | 未装配 |
      | 已跳过   | MCP    | 重新配置MCP空配置 | 未装配 |
      | 已跳过   | hooks  | 重新配置hooks空配置 | 未装配 |
