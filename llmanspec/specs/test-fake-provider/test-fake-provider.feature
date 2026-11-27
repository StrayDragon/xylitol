# language: zh-CN
# purpose: Fake 与 mock provider 按脚本步骤返回确定性响应，供 agent 行为测试。
@flow
功能: test-fake-provider

  @req:r38
  规则: fake-provider
    System 须提供 FakeProvider，直接 impl XyModel，经 ScenarioStep 序列返回预配置响应。

    场景: 假厂商适配器路径
      当 读取 fake provider 装配
      那么 经统一路径暴露且按步骤返回
  @req:r45
  规则: scenario-orchestration
    System 须支持编排多步场景：text -> tool_call -> tool_result -> text，含可配置 delay 与经 ScenarioStep 的错误注入。

    场景: 场景编排形状
      当 读取场景编排能力
      那么 支持多步与延迟与错误注入

  场景大纲: 假厂商场景回放推进
    假如 回放处于 <from>，当前步骤为 <step>
    当 执行 <event>
    那么 回放进入 <to>

    例子:
      | from     | step   | event        | to          |
      | 未编排   | 文本   | 载入场景脚本 | 待回放      |
      | 待回放   | 文本   | 模型请求一次 | 已回放文本  |
      | 已回放文本 | 工具调用 | 模型请求一次 | 已回放工具调用 |
      | 已回放工具调用 | 工具结果 | 注入工具结果 | 待回放 |
      | 待回放   | 文本   | 注入错误     | 已出错      |
      | 已出错   | 文本   | 重置场景     | 未编排      |
      | 已回放文本 | 文本 | 场景耗尽     | 已耗尽      |
      | 已耗尽   | 文本   | 重置场景     | 未编排      |
