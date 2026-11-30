# language: zh-CN
# purpose: 只读子代理按配置装配，另建隔离 runtime 与临时会话且只暴露只读工具。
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
    只读装配以 @req 场景「配置子代理注册只读工具」为可执行真源；本图只示推进方向。
    `subagent` 配置存在时 须注册 `subagent_readonly`；工具 须另建隔离 runtime 与临时会话，不共享父 session；可见工具 须只含配置允许的只读工具（默认 read / grep / find / ls / ffgrep / fffind），不得含 write / edit / bash；父级取消 须 abort 子 runtime。子代理返回最后 assistant 文本；空文本 须报错。

    场景: 配置子代理注册只读工具
      假如 配置含 subagent tools
      当 内核装配子代理
      那么 工具注册表含 subagent_readonly

  @flow
  场景大纲: 子代理装配推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未装配 | 内核装配 | 已跳过 | config=未配置 |
      | 未装配 | 内核装配已配置 | 已装配 | config=已配置 |
      | 已装配 | 调用子代理 | 运行中 | config=已配置 |
      | 运行中 | 返回最终文本 | 已完成 | config=已配置 |
      | 运行中 | 返回空文本 | 已失败 | config=已配置 |
      | 运行中 | 父级取消 | 已中止 | config=已配置 |
      | 已完成 | 再次调用 | 运行中 | config=已配置 |
      | 已失败 | 再次调用 | 运行中 | config=已配置 |
      | 已中止 | 再次调用 | 运行中 | config=已配置 |
      | 已跳过 | 补写配置 | 未装配 | config=未配置 |
      | 已装配 | 移除配置 | 未装配 | config=已配置 |
      | 运行中 | 移除配置 | 未装配 | config=已配置 |
      | 已完成 | 移除配置 | 未装配 | config=已配置 |
      | 已失败 | 移除配置 | 未装配 | config=已配置 |
      | 已中止 | 移除配置 | 未装配 | config=已配置 |
