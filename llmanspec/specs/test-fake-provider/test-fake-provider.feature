# language: zh-CN
# purpose: Fake 与 mock provider 按脚本步骤返回确定性响应，供 agent 行为测试。
功能: test-fake-provider

  @req:r38
  规则: fake-provider
    System 须提供 FakeProvider，直接 impl XyModel，经 ScenarioStep 序列返回预配置响应。

    场景: 假厂商适配器路径
      当 读取 fake provider 装配
      那么 经统一路径暴露且按步骤返回
  @req:r45
  规则: scenario-orchestration
    可执行真源见 @req 场景「场景编排形状」；本图只示回放方向。
    System 须支持编排多步场景：text -> tool_call -> tool_result -> text，含可配置 delay 与经 ScenarioStep 的错误注入。

    场景: 场景编排形状
      当 读取场景编排能力
      那么 支持多步与延迟与错误注入

  @flow
  场景大纲: 假厂商场景回放推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未编排 | 载入场景脚本 | 待回放 | step=文本 |
      | 待回放 | 模型请求一次 | 已回放文本 | step=文本 |
      | 已回放文本 | 模型请求一次 | 已回放工具调用 | step=工具调用 |
      | 已回放工具调用 | 注入工具结果 | 待回放 | step=工具结果 |
      | 待回放 | 注入错误 | 已出错 | step=文本 |
      | 已出错 | 重置场景 | 未编排 | step=文本 |
      | 已回放文本 | 场景耗尽 | 已耗尽 | step=文本 |
      | 已耗尽 | 重置场景 | 未编排 | step=文本 |
