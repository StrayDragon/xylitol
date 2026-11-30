# language: zh-CN
# purpose: Shell 进程管理负责子进程派生、进程组整树终止与退出回收。
功能: infra-process

  @req:r1493
  规则: bash-discovery
    System 须跨平台定位可用的 bash：Windows 上 Git Bash，Unix 上 /bin/bash，回退到 sh。

    场景: bash路径发现
      当 请求跨平台 bash 定位
      那么 返回可执行 shell 配置
  @req:r1494
  规则: shell-env
    System 须构造注入 agent bin 目录后的 shell PATH 环境。

    场景: shell环境变量路径查找
      当 读取 shell 环境装配边界
      那么 以 PATH 定位可执行 bash
  @req:r1495
  规则: process-group
    System 须支持按进程整树终止：在所有平台上结束目标进程及其所有子进程。

    场景: 杀死进程树回收
      当 以整树终止子进程
      那么 目标进程及其子进程一并结束
  @req:r1496
  规则: child-wait
    子进程等待以 @req 场景「子项等待带回收守卫」为可执行真源；本图只示生命周期方向。
    System 须等待子进程退出并取得 exit code，不得因 detached 后代进程持有继承 stdio handle 而挂起。

    场景: 子项等待带回收守卫
      当 读取外部工具进程回收边界
      那么 等待退出取得状态且整树回收

  @flow
  场景大纲: 子进程生命周期推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未启动 | 发现shell路径 | 已就绪 | os=Unix |
      | 未启动 | 发现GitBash | 已就绪 | os=Windows |
      | 未启动 | 回退到sh | 已就绪 | os=Unix |
      | 已就绪 | 注入bin路径 | 环境已装配 | os=Unix |
      | 环境已装配 | 派生进程组 | 运行中 | os=Unix |
      | 运行中 | 等待退出 | 已退出 | os=Unix |
      | 运行中 | 整树终止 | 已终止 | os=Unix |
      | 运行中 | 整树终止Windows | 已终止 | os=Windows |
      | 已退出 | 回收句柄 | 已回收 | os=Unix |
      | 已终止 | 回收句柄 | 已回收 | os=Unix |
      | 已回收 | 复位派生 | 未启动 | os=Unix |
