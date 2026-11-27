# language: zh-CN
# purpose: 产品 TUI 面只承担面本地能力，其余能力交给 host 角色执行。
@flow
功能: app-tui

  @req:r1164
  规则: three-surfaces-coexist
    print（cli）、server（HTTP 监听器）与 tui（交互面）应用面 须共存；不得以统一为名删除任一传输面。

    场景: 三个应用表面于缺省feature设置
      当 读取 Cargo 特性表
      那么 默认集为 cli 与 tui 与 otel 与 server 与 mcp
      并且 可选能力 flag 为现用名且内置能力无 flag
  @req:r1165
  规则: reuse-contract
    产品 TUI 须经协议契约、应用缝与 agent 公共入口导入，不得 reach agent 子模块内部或 infra；不得依赖已删除的独立 domain 顶栏。斜杠语义 须复用 protocol::Command。

    场景: TUI导入经公开契约仅
      当 读取库公开入口的重导出清单
      那么 清单覆盖 Xy 核心契约类型
  @req:r1166
  规则: no-skeleton-spray
    产品 TUI 面下每个新增源文件 须在同一变更内由真实入口驱动；不得用 #[allow(dead_code)] 落地未驱动骨架。死码分诊规则由架构 AGENTS 与 l8ng-audit-dead-code skill 承载。

    场景: 无未驱动骨架文件
      当 读取 crate 根的死代码允许写法
      那么 无全局 allow 且单项抑制带理由
  @req:r1163
  规则: capability-index
    产品 TUI 行为细节 须由 app-tui-host / app-tui-bridge / app-tui-transcript / app-tui-fixed-zone / app-tui-input / app-tui-commands 各自约束；引擎与四层 harness 须由 package-tui-*（含 package-tui-testing）约束，不得在本索引重复实现史细节。

    场景: 索引指向至每能力规则
      当 读取 tui 面 AGENTS 摘要
      那么 摘要写明先读产品代码与 DESIGN.md
      并且 摘要写明改色板须跑 token 闸
  @req:r1162
  规则: TUI 只承担面本地
    产品 TUI 须只执行面本地能力（键盘、绘制、TTY、本机编辑器、剪贴板）。依赖工作区、模型、MCP 或会话生命周期的能力 须由 host 角色执行。载体切分与同进程保留见 app-tui-bridge atb4。不得把剪贴板等面本地能力交给远程 host 写入本机盘。

    场景: 表面本地剪贴板与Host资源
      当 以主机泵注入剪贴板图片后按粘贴键
      那么 编辑器插入落盘路径文本且路径经 Driver 暂存
      当 以主机泵注入含连接态的资源快照后提交 "/mcp"
      那么 MCP 面板槽打开且列出连接态且未因开面板 abort agent
  @req:r3324
  规则: mcp-panel-authorize-slot-lifecycle
    `/mcp` 面板的授权动作 须 请求 MCP 授权意图并保留面板打开；同一事件的关槽 不得 取消刚请求的授权意图。授权流程成功 须 关闭面板并以滚动提示暴露授权 URL 与过期时间；失败 须 保持面板并以滚动提示暴露失败原因供重试。由组件测试覆盖（harness 单测），不扩 BDD step。

  @req:r3338
  规则: overlay-focus-single-truth
    overlay 焦点 须 由单一状态对象承载（root 焦点 / overlay 焦点 / 恢复态）；hidden overlay 不得被聚焦；对账入口 须 单点，不得 散写三字段。由单测覆盖。

  场景大纲: 面板槽生命周期推进
    假如 面板槽处于 <from>，面板类别为 <panel>
    当 执行 <event>
    那么 面板槽进入 <to>

    例子:
      | from     | panel  | event        | to          |
      | 已关闭   | MCP    | 打开面板     | 待授权      |
      | 已关闭   | 资源   | 打开资源面板 | 已打开      |
      | 待授权   | MCP    | 请求授权意图 | 待授权      |
      | 待授权   | MCP    | 授权成功     | 已关闭      |
      | 待授权   | MCP    | 授权失败     | 待授权      |
      | 已打开   | 资源   | 关闭面板     | 已关闭      |
      | 已关闭   | 资源   | 打开面板资源 | 已打开      |
      | 已打开   | MCP    | 关闭MCP面板  | 已关闭      |
