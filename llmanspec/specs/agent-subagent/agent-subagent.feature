# language: zh-CN
# purpose: 只读子代理按配置装配，另建隔离 runtime 与临时会话且只暴露只读工具。
@flow
功能: agent-subagent

  @req:r2999
  规则: 未配置零装配
    配置不含 `subagent` 时 不得注册 `subagent_readonly`、不得创建子 runtime、不得引入可感知运行时成本。

    场景: 未配置子代理零装配
      假如 配置不含 subagent
      当 内核装配子代理
      那么 工具注册表不含 subagent_readonly

  @req:r3000
  规则: 配置后注册只读子代理
    `subagent` 配置存在时 须注册 `subagent_readonly`；工具 须另建隔离 runtime 与临时会话，不共享父 session；可见工具 须只含配置允许的只读工具（默认 read / grep / find / ls / ffgrep / fffind），不得含 write / edit / bash；父级取消 须 abort 子 runtime。子代理返回最后 assistant 文本；空文本 须报错。

    场景: 配置子代理注册只读工具
      假如 配置含 subagent tools
      当 内核装配子代理
      那么 工具注册表含 subagent_readonly

  场景大纲: 子代理装配推进
    假如 子代理处于 <from>，配置状态为 <config>
    当 执行 <event>
    那么 子代理进入 <to>

    例子:
      | from     | config | event        | to          |
      | 未装配   | 未配置 | 内核装配     | 已跳过      |
      | 未装配   | 已配置 | 内核装配已配置 | 已装配    |
      | 已装配   | 已配置 | 调用子代理   | 运行中      |
      | 运行中   | 已配置 | 返回最终文本 | 已完成      |
      | 运行中   | 已配置 | 返回空文本   | 已失败      |
      | 运行中   | 已配置 | 父级取消     | 已中止      |
      | 已完成   | 已配置 | 再次调用     | 运行中      |
      | 已失败   | 已配置 | 再次调用     | 运行中      |
      | 已中止   | 已配置 | 再次调用     | 运行中      |
      | 已跳过   | 未配置 | 补写配置     | 未装配      |
      | 已装配   | 已配置 | 移除配置     | 未装配      |
      | 运行中   | 已配置 | 移除配置     | 未装配      |
      | 已完成   | 已配置 | 移除配置     | 未装配      |
      | 已失败   | 已配置 | 移除配置     | 未装配      |
      | 已中止   | 已配置 | 移除配置     | 未装配      |
