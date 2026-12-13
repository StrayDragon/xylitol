# language: zh-CN
# purpose: 分层改写期间仍要守住的产品可观察后果（print 同进程、RPC 入口、单写者、嵌入不占端口）；装配官方插件时未配置的 MCP 与 hooks 不连外进程，跨端走 JSON-RPC 2.0 信封。代码组织真源是 AGENTS 与规划 §2，本文件不钉模块布局。
# scope-note: 装配视角：不写会话实例化、hooks 改走事件总线、热路径耗时。叶子插件经装配适配层使用 rutis-bridge 不在本文件范围。不钉 crate 路径与类型名。未配置 MCP、信封宣告、无会话跑一轮 与既有 capability 同观察点，本文件从装配视角再锁。
# scope-note: 不描述 crate / 层目录。

功能: layer-architecture

  @req:r1520
  规则: 队列改向可解析
    线协议 JSON 必须能解析 steer、follow_up、clear_queue。
    场景: 协议携带共享类型
      当 解析队列命令 steer、follow_up、clear_queue 的线协议 JSON
      那么 分别得到 Steer、FollowUp 与 ClearQueue 变体

  @req:r1531
  规则: print 是 CLI 子模式
    print 必须作为 CLI 子命令解析，--session 必须生效。
    场景: print为CLI子模式
      当 xylitol print --session sid --trust --model m hi
      那么 解析成功且 --session 生效

  @req:r1532
  规则: server 产品入口
    产品入口必须是 POST /rpc 与 WS /rpc（同一方法表）。不得以 /api/v1 REST 为产品真源。
    场景: 服务端表面RPC入口
      当 服务端在空闲端口上启动
      并且 POST /rpc 调用 host.describe
      那么 应答为产品成功且 id 回显
      并且 不暴露 /api/v1 产品 REST

    场景大纲: 产品入口判定
      假如 客户端访问 <入口形态>
      当 server 处理该请求
      那么 <产品地位>

      例子:
        | 入口形态 | 产品地位 |
        | POST /rpc | 产品真源入口 |
        | WS /rpc | 产品真源入口且同一方法表 |
        | /api/v1 REST | 不得作为产品真源 |

  @req:r1533
  规则: server 健康与 RPC
    启动 server 必须暴露 POST /rpc、WS /rpc 与 GET /healthz。
    场景: 运行时在线于基建
      当 启动 app::server 运行时
      那么 暴露 POST /rpc、WS /rpc 与 GET /healthz

    场景大纲: server 端点暴露判定
      假如 server 完成 <启动阶段>
      当 枚举监听端点
      那么 <暴露要求>

      例子:
        | 启动阶段 | 暴露要求 |
        | 监听就绪 | POST /rpc 必须暴露 |
        | 监听就绪 | WS /rpc 必须暴露 |
        | 监听就绪 | GET /healthz 必须暴露 |

  @req:r1534
  规则: agent 可无会话跑一轮
    未绑定 session 时，无工具 agent 必须能跑完一轮并出现 AgentEnd。
    场景: agent运行无会话绑定
      假如 未注册 should_stop_after_step 的无工具 agent
      当 运行 AgentRuntime
      那么 正常出现 AgentEnd 且恰好一轮 StepStart

  @req:r1521
  规则: 元数据事件不崩模型
    经桥缝注入模型选择与 thinking 档位时，模型不得 panic，条目与相位必须不变。
    场景: 投影于agent渲染于应用
      当 以桥缝注入元数据事件（模型选择与 thinking 档位）
      那么 模型不 panic 且条目与相位不变

  @req:r1519
  规则: Server 与 Print 同缝重载
    idle 提交 /reload 必须经共享缝完成。
    场景: 重载共享按服务端与print
      当 以主机泵在 idle 提交 "/reload"
      那么 重载经共享缝完成且尾插 Reload 步进汇总

  @req:r1518
  规则: MCP 随配置切换工具集
    先后用两组工具配置装配时，工具集必须随配置变化。
    场景: MCP配置经嵌入缝
      当 以两组不同工具集的 fixture 配置先后装配
      那么 工具集随配置变化

  @req:r1516
  规则: TUI 消费 session-tree
    idle 提交斜杠 session-tree 必须打开会话树，且不得当成 prompt 调用 run。
    场景: 分发被消费按TUI
      当 以主机泵在 idle 提交斜杠 session-tree
      那么 会话树打开且未作为 prompt 调用 run

  @req:r1528
  规则: thinking 按族分流
    medium 与 off 档注入各族请求体时，Responses / Completions / Anthropic 必须按 compat 分流，off 档必须省略字段。
    场景: 厂商diff收纳于桥缝
      当 以 medium 与 off 档解析请求 thinking 并注入各族请求体
      那么 Responses 用 reasoning.effort 且 Completions 随 compat 分流且 Anthropic 随 compat 分流且 off 档省略字段

  @req:r1511
  规则: reload 双端一次
    idle 提交 /reload 必须完成一次运行时重载。
    场景: 重载双结束效果
      当 以主机泵在 idle 提交 "/reload"
      那么 重载经共享缝完成且尾插 Reload 步进汇总
      那么 运行时重载调用恰一次

  @req:r1512
  规则: print 不占监听
    print 必须同进程完成一轮对话，且不得要求先占用监听地址。
    场景: 嵌入print无监听
      当 以同进程驱动完成一轮 print 对话
      那么 对话完成且未要求监听器

  @req:r1513
  规则: 会话是最小单元
    /session-resume 必须打开 Resume 面板并列举可恢复会话。
    场景: 会话作为最小单测
      当 以主机泵注入可恢复会话列表后提交 "/session-resume"
      那么 Resume 面板槽打开且经驱动列举可恢复会话

  @req:r1514
  规则: 一 session 一写者
    同会话的并发写入 须经该会话信箱的顺序消费物理化为单写者：同会话第二路写入必须被稳定处理，不得靠协议写者令牌误伤同进程第二客户端。
    场景: 第二次写者拒绝带冲突
      假如 向 POST /rpc 发送 prompt 请求
      当 server 处理 prompt
      并且 另一客户端对同会话发送 steer
      那么 同进程第二客户端不得因协议写者令牌被拒

  @req:r1535
  规则: 进程内驱动无 Deref 包装
    进程内驱动必须自身实现端口，不得经 Deref 包装把调用绕过端口。由类型与组合根覆盖，不得单独扩 BDD step。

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
  规则: codemode插件装配
    codemode 为官方可替换插件；未配置或 enabled=false 时 不得注册 run_code/中间件/catalog；配置启用时 须经 kernel 装配并注入 catalog/dispatch。由装配单测覆盖，不扩 BDD step。

  @req:r3314
  规则: context-inject默认装配
    默认装配无独立转移函数；本图只示装配方向，行为由装配单测覆盖。
    context-inject 插件 必须 默认装配（未配置也装配，内置 drift 注入器）；不得 因未配置而跳过。

  @flow
  场景大纲: 插件装配推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未装配 | 配置为空 | 已跳过 | kind=MCP |
      | 未装配 | 配置有服务 | 已装配 | kind=MCP |
      | 未装配 | 脚本配置为空 | 已跳过 | kind=hooks |
      | 未装配 | 配置有脚本 | 已装配 | kind=hooks |
      | 未装配 | 插件未启用 | 已跳过 | kind=codemode |
      | 未装配 | 配置启用 | 已装配 | kind=codemode |
      | 已装配 | 停用配置 | 已停用 | kind=MCP |
      | 已装配 | 停用脚本配置 | 已停用 | kind=hooks |
      | 已装配 | 关闭开关 | 已停用 | kind=codemode |
      | 已跳过 | 配置启用 | 已装配 | kind=codemode |
      | 已停用 | 重新配置MCP | 未装配 | kind=MCP |
      | 已停用 | 重新配置hooks | 未装配 | kind=hooks |
      | 已停用 | 重新配置codemode | 未装配 | kind=codemode |
      | 已跳过 | 重新配置MCP空配置 | 未装配 | kind=MCP |
      | 已跳过 | 重新配置hooks空配置 | 未装配 | kind=hooks |
