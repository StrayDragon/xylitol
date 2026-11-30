# language: zh-CN
# purpose: AgentMessage 作为会话真源，经 project_for_llm 投影为模型消息词表。
# c2833 拆分承接：自 plugins/xylitol-official-plugin-provider-openai/llmanspec/specs/provider-openai 平移（bridge-rootside-rules），原文保 id。
功能: agent-llm-projection

  @req:r1543
  规则: session-vs-llm-vocab
    AgentMessage 须作为 session/agent 真源语义，以组合表达：Llm(XyLlmMessage) 与 Env(EnvMessage)。物理模块 须位于 protocol 根（供 ports/wire 签名与 infra 可见）；agent 须提供 project_for_llm 并将类型再导出。agent MAY 依赖 bridge DTO；不得再维护平行 LLM 叶 enum；不得依赖 bridge HTTP/vendor SDK。发往模型前 须在 agent 内经 project_for_llm 得到 Vec<XyLlmMessage>。不得将 AgentMessage 作为 XyModel 端口入参。

    场景: 会话对照模型词表边界
      当 读取消息词汇分层
      那么 AgentMessage 以组合表达且协议词汇单一
  @req:r1559
  规则: 主仓映射层
    主仓 agent 须经 project_for_llm（或等价）将 AgentMessage 投影为 Vec<XyLlmMessage>：Llm 臂 须 passthrough；Env 折叠策略留在 agent。XyModel 调用方 须只传递投影后的 LLM DTO。agent MAY 依赖 bridge DTO 以组合 AgentMessage::Llm；agent 不得直接依赖 xylitol_official_plugin_provider_openai 的 HTTP/vendor SDK 类型。

    场景: 投影经模型项目
      当 读取主仓投影入口
      那么 AgentMessage 经投影为协议消息

  @req:r2968
  规则: no-raw-workflow-block
    发往 provider 的 assistant 文本 不得包含原始 `<plan>{json}</plan>` workflow 控制块；workflow 状态 只经工具调用与 `WorkflowUpdated` 事件传递。由 workflow 插件单测覆盖。

  @req:r3312
  规则: context-reminder-history-row
    投影顺序以 @req 场景「提醒行先于用户消息投影」为可执行真源；本图只示推进方向。
    HistoryRow 放置的注入提醒 必须 以 custom_message 条目持久化（custom_type = context_reminder），并 必须 在 LLM 投影中作为 system-reminder 行呈现；该条目 必须 先于该 turn 的用户消息条目落盘。Ephemeral 放置 不得 持久化。由投影单测覆盖。

    场景: 提醒行先于用户消息投影
      假如 会话先写入一条 context_reminder 提醒行再写入用户消息
      当 构建 LLM 投影
      那么 提醒以 system-reminder 行出现在用户消息之前

  @flow
  场景大纲: 会话消息投影推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 待投影 | 执行投影 | 模型已就绪 | origin=会话 |
      | 待投影 | 折叠环境消息 | 模型已就绪 | origin=环境 |
      | 模型已就绪 | 追加消息 | 待投影 | origin=会话 |
      | 模型已就绪 | 追加提醒行 | 待投影 | origin=环境 |
      | 待投影 | 注入控制块 | 已拒绝 | origin=工作流 |
      | 已拒绝 | 改写投影 | 模型已就绪 | origin=工作流 |
      | 模型已就绪 | 清空投影 | 待投影 | origin=会话 |
      | 已拒绝 | 清空投影 | 待投影 | origin=工作流 |
