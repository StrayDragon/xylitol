# language: zh-CN
# purpose: LSP/DAP 工具插件：未配置零装配；配置后分别注册 lsp_* 与 dap_* 工具，经 lspz / dapz 压缩输出进入模型工具语境。全协议覆盖、补全 / 重构 / 格式化、daemon 复用、多会话池与全 DAP 命令覆盖不在本文件范围。

功能: infra-lsp

  @req:r2993
  规则: LSP未配置零装配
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
  规则: LSP后端显式相位
    LSP 后端句柄 须 以显式相位（未启动 / 运行中 / 已死）表示；后端崩溃后请求 须 显式报不可用，不得 向死进程发请求；下一次调用 须 重建一次并记录重启观测。转移闭集 须以本大纲固定，并由 cargo test 逐行驱动后端相位处理对拍。

    @state
    场景大纲: LSP后端相位转移

      例子:
        | 当前 | 触发 | 目标 |
        | NotStarted | 首次调用 | Running |
        | Running | 传输错误 | Dead |
        | Dead | 下一次调用 | Running |
        | Running | 卸载 | NotStarted |

  @req:r2996
  规则: DAP未配置零装配
    配置不含 `dap` 时 不得注册任何 `dap_` 前缀工具、不得 spawn 调试适配器、不得引入可感知运行时成本。

    场景: 未配置DAP零装配
      假如 配置不含 dap
      当 内核装配 LSP DAP
      那么 工具注册表不含 dap 前缀工具

  @req:r2997
  规则: 配置后注册 DAP 工具
    `dap` 配置存在时 须注册 `dap_launch` / `dap_stack` / `dap_scopes` / `dap_variables` / `dap_evaluate` / `dap_continue` / `dap_disconnect`；`backend` 与 `cwd` 须驱动 dapz AgentHandle；首次工具调用才启动适配器；`dap_disconnect` 须释放会话；卸载 须 disconnect 并 terminate。工具失败 须以 XyToolError 可观察，不得静默空成功。

    场景: 配置DAP注册工具
      假如 配置含 dap backend debugpy
      当 内核装配 LSP DAP
      那么 工具注册表含 dap_launch 与 dap_stack 与 dap_evaluate 与 dap_disconnect

  @req:r3349
  规则: DAP后端显式相位
    DAP 后端句柄 须 以显式相位（未启动 / 运行中 / 已死）表示；后端崩溃后请求 须 显式报不可用，不得 向死进程发请求；下一次调用 须 重建一次并记录重启观测。转移闭集 须以本大纲固定，并由 cargo test 逐行驱动后端相位处理对拍。

    @state
    场景大纲: DAP后端相位转移

      例子:
        | 当前 | 触发 | 目标 |
        | NotStarted | 首次调用 | Running |
        | Running | 传输错误 | Dead |
        | Dead | 下一次调用 | Running |
        | Running | 断开 | NotStarted |
