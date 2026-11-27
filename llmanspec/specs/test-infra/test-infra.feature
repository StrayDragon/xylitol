# language: zh-CN
# purpose: 测试基础设施提供假 provider、临时目录 RAII 清理与 TUI 端到端隔离。
@flow
功能: test-infra

  @req:r39
  规则: faux-provider
    System 须提供 FauxProvider，返回预配置的响应步骤，无需网络调用，用于确定性 agent 测试。

    场景: 伪厂商无网络
      当 读取 faux provider 装配入口
      那么 按响应步骤返回且无需网络
  @req:r46
  规则: test-harness-tools
    System 须通过 rstest-bdd 场景/测试函数测试工具，使用 given/when/then 类型化占位符步骤，每个场景对应一个测试函数。

    场景: BDD夹具步进类型化
      当 读取 BDD 测试基建清单
      那么 场景以类型化占位符步骤且逐场景一测试
  @req:r54
  规则: temp-file-raii
    所有创建临时文件的测试 须使用 RAII 清理（tempfile crate），执行后 不得遗留产物。

    场景: 临时文件RAII清理
      当 读取测试临时目录基建
      那么 RAII 清理且不留产物
  @req:r57
  规则: async-test-timeout
    依赖外部时序（网络 / 子进程 / 挂钟等待）的异步集成场景 须用 with_test_timeout 辅助函数包裹等待主体（默认 10s），防止 CI 因死锁或 mock 失败挂起；纯内存异步场景 SHOULD 复用同一辅助统一收口。不得以「断言该辅助存在」的文本探针替代真实包裹（名实不符即债务）。

    场景: 异步测试超时守卫
      当 外部时序场景以 with_test_timeout 包裹等待主体
      那么 超时辅助被真实调用且不得仅以源码探针自证
  @req:r60
  规则: no-fixed-tmp-paths
    测试 不得使用固定名称的硬编码 /tmp 路径；须使用唯一自动生成路径以支持并行执行。

    场景: 无固定临时路径路径
      当 扫描测试固定临时路径
      那么 使用唯一自动生成路径
  @req:r63
  规则: tui-e2e-isolation
    TUI 端到端测试（portable-pty 与 tmux）须与主测试矩阵隔离：须位于 workspace 级 tests/tui_e2e/（非 crates/xylitol-tui/tests/），须标记 #[ignore] 或由 feature flag 门控，默认 cargo test 不运行，须经专用 justfile 目标（test-tui-e2e）调用。tmux smoke 须额外要求 tmux 二进制存在（缺失则 skip 并给出清晰消息），并为 spawned session 设置 TERM=xterm-256color。每个 tmux session 须使用唯一名称（基于 PID 或时间戳）以支持并行，须经 Drop guard 在 panic 时也 kill，避免泄漏 session。

    场景: TUI端到端工作区隔离
      当 读取 TUI 端到端测试布局
      那么 独立于主矩阵

  @req:r3238
  规则: mcp-stateful-fixture
    MCP 状态化 fixture 须位于 tests/support/，使用 Python 官方 SDK mcp==2.3.0 的 MCPServer 与 PEP 723 inline metadata；uv run 直接运行且不初始化 venv；现有 minimal fixture 不得改动；CI 须安装 uv 并运行 fixture self-check。

  场景大纲: 临时产物清理推进
    假如 测试资源处于 <from>，资源类型为 <kind>
    当 执行 <event>
    那么 测试资源进入 <to>

    例子:
      | from     | kind     | event        | to          |
      | 未创建   | 临时目录 | 创建资源     | 已创建      |
      | 已创建   | 临时目录 | 测试结束     | 已清理      |
      | 未创建   | 端到端会话 | 创建会话资源 | 已创建      |
      | 已创建   | 端到端会话 | 会话结束     | 已清理      |
      | 已创建   | 端到端会话 | 测试panic    | 已清理      |
      | 未创建   | MCP夹具  | 自检通过     | 已创建      |
      | 未创建   | MCP夹具  | 自检失败     | 已跳过      |
      | 已清理   | 临时目录 | 创建资源     | 已创建      |
      | 已跳过   | MCP夹具  | 重跑自检     | 已创建      |
      | 已清理   | 临时目录 | 重新创建     | 未创建      |
      | 已清理   | 端到端会话 | 重新创建会话 | 未创建    |
      | 已创建   | MCP夹具  | 释放夹具     | 未创建      |
      | 已跳过   | MCP夹具  | 放弃夹具     | 未创建      |
