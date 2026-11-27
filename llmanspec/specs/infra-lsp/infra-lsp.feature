# language: zh-CN
# purpose: LSP 工具插件：未配置零装配；配置后注册 lsp_diagnostics / lsp_symbols / lsp_hover，经 lspz 压缩输出进入模型工具语境。全协议覆盖、补全 / 重构 / 格式化与 daemon 复用不在本文件范围。

功能: infra-lsp

  @req:r2993
  规则: 未配置零装配
    配置不含 `lsp` 时 不得注册任何 `lsp_` 前缀工具、不得 spawn LSP server、不得引入可感知运行时成本。

    场景: 未配置LSP零装配
      假如 配置不含 lsp
      当 内核装配 LSP DAP
      那么 工具注册表不含 lsp 前缀工具

  @req:r2994
  规则: 配置后注册 LSP 工具
    `lsp` 配置存在时 须注册 `lsp_diagnostics` / `lsp_symbols` / `lsp_hover`；`backend` 与 `language` 须驱动 lspz AgentHandle；首次工具调用才启动 LSP server；卸载 须 shutdown。工具失败 须以 XyToolError 可观察，不得静默空成功。

    场景: 配置LSP注册工具
      假如 配置含 lsp backend basedpyright
      当 内核装配 LSP DAP
      那么 工具注册表含 lsp_diagnostics 与 lsp_symbols 与 lsp_hover

  @req:r3348
  规则: lsp-agent-phase-explicit
    LSP 后端句柄 须 以显式相位（未启动 / 运行中 / 已死）表示；后端崩溃后请求 须 显式报不可用，不得 向死进程发请求；下一次调用 须 重建一次并记录重启观测。由单测覆盖。

    场景大纲: LSP后端相位转移
      假如 后端句柄当前相位为 <from>
      当 发生 <event>
      那么 后端句柄相位为 <to>

      例子:
        | from       | event      | to        |
        | NotStarted | 首次调用   | Running   |
        | Running    | 传输错误   | Dead      |
        | Dead       | 下一次调用 | Running   |
        | Running    | 卸载       | NotStarted |
