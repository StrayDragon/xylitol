# language: zh-CN
# purpose: 产品 TUI 项目信任选择器（ChoicePrompt）；信任后 yolo。

功能: app-tui-trust

  @req:r1374
  规则: choice-prompt-not-stdio
    产品 TUI 路径（默认裸跑或 tui 动词）在需要 Ask trust 时 须在 raw-mode TUI 内用 crates/xylitol-tui ChoicePrompt（替换 editor 槽）完成选择；不得调用 prompt_trust_options_stdio 或等价 stderr 数字菜单。

    场景: 信任问卷使用选择提示词于TUI
      假如 项目尚未信任
      当 启动需 Trust 闸的路径
      那么 仍走 Trust ChoicePrompt 而非 ask 工具

    场景: 选择槽替换编辑器
      假如 ChoicePrompt 因 ask 打开
      当 产品 TUI 渲染 editor 槽
      那么 槽为 ChoicePrompt 且标题含 Ask
  @req:r1375
  规则: theme-and-cancel
    Trust ChoicePrompt 须使用 Palette::dark()（或等价）choice_prompt_theme；Esc/取消 须视为不信任（deny）；提交 须经 TrustManager 写入持久 store。

    场景: 信任选择主题与取消
      当 读取 trust 选择器主题与取消收口
      那么 主题出自 dark 且取消记为不信任

    场景大纲: 信任选择收口判定
      假如 用户在 Trust ChoicePrompt <选择动作>
      当 选择器收口
      那么 <收口结果>

      例子:
        | 选择动作 | 收口结果 |
        | 提交信任选项 | 经 TrustManager 写入持久 store |
        | Esc 或取消 | 视为不信任（deny） |
  @req:r1376
  规则: yolo-after
    项目已信任后产品 TUI 不得实现逐工具审批 UI；工具默认执行；须保留 hook 扩展点。

    场景: 钩子点保持之后信任
      假如 注册匹配 bash 的 before 拒绝 hook
      当 运行 AgentRuntime 触发 bash
      那么 tool-error 回写且未执行

    场景大纲: 已信任工具执行判定
      假如 项目已信任且发生 <工具事件>
      当 工具批次进入执行
      那么 <执行结果>

      例子:
        | 工具事件 | 执行结果 |
        | 常规工具调用 | 默认执行且无逐工具审批 UI |
        | before hook 拒绝 | 回写 tool-error 且不执行 |
  @req:r1377
  规则: slash-persist-no-auto-reload
    产品 /trust slash 须经 Driver/composition 缝调用 TrustManager（或等价端口）持久化 cwd/parent/deny 决策；不得从 app/tui 直接 reach infra::trust；不得解冻 Choice/Plate 活板作为本命令唯一路径；写盘成功后本会话 不得自动重载项目 skills/MCP/context（用户显式 /reload 或重启除外）。

    场景: 信任斜杠持久化无自动重载
      当 读取 trust slash 的缝接线
      那么 经 Driver 缝持久化且本会话不自动重载

  @req:r3307
  规则: 信任门禁答案 fail-closed
    trust 门禁 须按稳定 key 解析 ChoicePrompt 答案；解析失败、key 未命中或下标越界 须视为取消（不信任）并拒绝项目资源加载；不得默认放行。

    场景: 信任门禁垃圾答案取消
      假如 trust 选择器返回垃圾答案
      当 解析 trust 答案
      那么 结果为取消且不加载项目资源

    场景大纲: 信任答案解析判定
      假如 ChoicePrompt 返回 <答案形态>
      当 经稳定 key 解析 trust 答案
      那么 <解析结果>

      例子:
        | 答案形态 | 解析结果 |
        | 命中稳定 key 的选项 | 按该选项决策提交 |
        | 无答案 | 视为取消（不信任） |
        | key 未命中任何选项 | 视为取消（不信任） |
        | 下标越界 | 视为取消（不信任）且拒绝项目资源加载 |

  @req:r3223
  规则: trust-human-confirm-only
    产品 TUI 的 trust 决策 只由人类确认产生；不得经 agent 工具或 elicitation 触发；提交 须带 tui 审计来源。
