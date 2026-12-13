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
    可执行真源见 @req 场景「场景编排形状」
    System 须支持编排多步场景：text -> tool_call -> tool_result -> text，含可配置 delay 与经 ScenarioStep 的错误注入。

    场景: 场景编排形状
      当 读取场景编排能力
      那么 支持多步与延迟与错误注入
