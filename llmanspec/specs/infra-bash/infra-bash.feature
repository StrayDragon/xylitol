# language: zh-CN
# purpose: 经 shell 子进程执行 Bash 命令，含流式输出、取消、子进程派生与进程组整树回收。

功能: infra-bash

  @req:r1429
  规则: 流式执行器
    System 须提供 XyBashExecutor，经 BashExecOpts 执行 shell 命令，携带可选 CancellationToken 与可选有界 mpsc chunk_tx 输出字节；chunk_tx 为 Some 时执行器 须在该通道发送输出块（Full 时发送方合并）；为 None 时 须静默累积且不要求回调。原 on_chunk 回调签名 不得保留为公共端口。
    场景: 回显经执行器
      假如 bash 工具即将执行 echo hello
      当 执行 bash echo hello
      那么 返回 output:hello 且未触发临时文件落盘

  @req:r1430
  规则: 中止与取消
    BashExecutor 须支持取消，杀死整个进程组并将结果标为 cancelled。

    场景: bang中止取消执行器
      假如 启动交互 bang 长命令后 abort
      当 检查 bash 结果
      那么 cancelled 为 true
  @req:r1431
  规则: 输出截断
    BashExecutor 须将输出截断到配置 max bytes，超限时将完整输出溢出到临时文件；返回给调用方/会话的 output 须为截断尾部，并 须追加 pi 形脚注 `[Full output: <path>. Truncated: <N> lines shown (<limit> limit)]`（path 不可用时用 `(unavailable)`）；未截断 不得追加该脚注。
    场景: 溢出至临时文件
      假如 bash 输出在上限边界以不完整 UTF-8 序列结束
      当 调用 truncate_output
      那么 输出在字符边界安全截断且不 panic

  @req:r1432
  规则: 会话条目
    新写入的 bang-bash 须持久化为 SessionEntry::Message（type=message），其 message 为 Env bashExecution（role=bashExecution），携带 command、output、exit_code、cancelled、truncated、full_output_path、exclude_from_context。不得再对新写入使用顶层 type=bashExecution 变体。读路径 不得将旧顶层 bashExecution/bash_execution 提升为合法上下文（按 agent-session-store s20 跳过该行并可观测 warn）。

    场景: bang执行已记录作为消息
      假如 存在会话 "fmt-bash"
      当 向会话追加 bash 执行记录（命令 "make test" 输出 "all ok"）
      那么 bash 记录行 type 为 message 且 role 为 bashExecution
  @req:r1433
  规则: bash 执行入口
    System 须经 Driver（或等价缝）暴露 bash 执行入口（execute_bash 或等价，含结果记录与中止）；单/双 bang 前缀 须在产品面路由到执行器。

    场景: 空闲bang路由至执行器
      当 以主机泵在 idle 提交 bang 命令
      那么 execute_bash 收到命令体且未调用 run
  @req:r1434
  规则: 上下文过滤
    构建 LLM 上下文（含 ReAct 从 store 播种的 history）时 System 须省略 exclude_from_context 为 true 的 bashExecution（Message 内 nested）；单 bang 默认纳入。不得依赖旧顶层 BashExecution 读提升。

    场景: 排除bash不于上下文
      当 以压后上下文检查 bash 排除
      那么 排除的 bash 条目不进上下文而普通条目保留
  @req:r1426
  规则: bash trait
    System 须在 BashOperations trait 后抽象 bash 执行，支持真实与 mock 实现供测试。
    场景: trait抽象可mock
      假如 构建无 bash executor 的 agent
      当 调用 execute_bash
      那么 返回提及 bash executor 未配置的错误且不 panic

  @req:r1427
  规则: bash hooks
    System 须支持 bash 执行的 pre-spawn 与 post-spawn hooks 以供扩展集成。

    场景: bash之前钩子拒绝
      假如 注册匹配 bash 的 before 拒绝 hook
      当 运行 AgentRuntime 触发 bash
      那么 tool-error 回写且未执行
  @req:r1428
  规则: 超时逐级升级
    当调用方提供有限超时时，System 须实现逐级超时：先 SIGTERM，5 秒宽限后 SIGKILL。未提供超时时 不得仅因默认秒数触发该升级路径。
    场景: 递增超时杀死
      假如 bash 运行 yes 命令
      当 stdout 超过 1MB 上限
      那么 子进程被杀并返回截断输出

  @req:r1435
  规则: 运行时可达 abort
    交互 bash 的取消入口 BangExecHandler::abort 须可从 AgentRuntime::abort（&self）到达，无需独占 &mut AgentCapabilities 才能在 Driver::abort 路径杀进程树；CancellationToken 取消后 须触发既有杀树路径（be2）。
    场景: 中止可达来自运行时
      假如 启动交互 bang 长命令后 abort
      当 检查 bash 结果
      那么 cancelled 为 true

  @req:r1436
  规则: 执行器超时可选
    XyBashExecutor / BashExecOpts 须支持可选超时；省略时的默认策略由调用方决定——产品工具层 须传入默认上限，执行器自身 不得硬编码秒数；仍可经 CancellationToken 取消。
    场景: 可选超时与缺失参数
      当 调用bash 不传命令参数
      那么 调用失败且返回 MissingArgument 错误码

  @req:r3351
  规则: bash结局枚举
    bash 结局无独立转移函数
    bash 结果 须 以显式结局枚举（完成 / 被终止 / 超时）表达；exit_code 语义单一（仅真实退出码，无退出码时为 None）。由单测覆盖。

    @flow
    场景大纲: bash执行结局流程

      例子:
        | 当前步骤 | 分支 | 下一步 |
        | 运行中 | 进程正常退出 | Completed |
        | 运行中 | 取消令牌触发 | Killed |
        | 运行中 | 调用方超时 | TimedOut |
        | 运行中 | 启动前已取消 | Killed |

  @req:r1493
  规则: 跨平台bash定位
    System 须跨平台定位可用的 bash：Windows 上 Git Bash，Unix 上 /bin/bash，回退到 sh。

    场景: bash路径发现
      当 请求跨平台 bash 定位
      那么 返回可执行 shell 配置
  @req:r1494
  规则: shell环境装配
    System 须构造注入 agent bin 目录后的 shell PATH 环境。

    场景: shell环境变量路径查找
      当 读取 shell 环境装配边界
      那么 以 PATH 定位可执行 bash
  @req:r1495
  规则: 进程树整树终止
    System 须支持按进程整树终止：在所有平台上结束目标进程及其所有子进程。

    场景: 杀死进程树回收
      当 以整树终止子进程
      那么 目标进程及其子进程一并结束
  @req:r1496
  规则: 子进程等待回收
    子进程等待以 @req 场景「子项等待带回收守卫」为可执行真源
    System 须等待子进程退出并取得 exit code，不得因 detached 后代进程持有继承 stdio handle 而挂起。

    场景: 子项等待带回收守卫
      当 读取外部工具进程回收边界
      那么 等待退出取得状态且整树回收
