# language: zh-CN
# purpose: 测试标准约定 BDD 与单元测试的分界、覆盖期望与 harness 要求。
@flow
功能: test-standards

  @req:r1834
  规则: BDD-vs-Unit 测试分界
    项目 须维护 documented 边界：BDD 场景覆盖端到端编排（agent loop、tool execution、session lifecycle、CLI dispatch）；单元测试覆盖纯算法、数据结构契约、组件内部状态机与错误类型行为。测试 不得在两层间重复覆盖。

    场景: BDD单测边界文档
      当 读取测试分界文档
      那么 明示端到端与纯逻辑边界
  @req:r1835
  规则: 核心数据类型测试覆盖
    agent/ 会话词汇与 protocol/ 端口签名类型 须有 #[cfg(test)] 模块验证关键路径：（1）serialization round-trip（适用时），（2）Display/From 转换，（3）constructor invariants。不得再以独立 domain/ 或 runtime_protocol/ 顶栏作为测试挂载点。

    场景: 核心数据类型已测
      当 扫描核心类型测试覆盖
      那么 关键路径有单测验证
  @req:r1836
  规则: 纯逻辑组件测试覆盖
    以下 agent/ 模块 须有 #[cfg(test)] 验证纯逻辑行为：queue.rs（MessageQueue 全部操作）、retry.rs（状态转换）、commands.rs（slash 解析）、config_value.rs（resolution）。不得要求已移除的 prompt templates.rs 展开测试。

    场景: 纯逻辑组件已测
      当 扫描纯逻辑组件测试
      那么 队列与重试等有单测
  @req:r1837
  规则: Session 子组件测试覆盖
    以下 agent/ 子组件 须有 #[cfg(test)]：model_manager.rs（cycle/select/thinking）、tool_manager.rs（register/filter）、skill_manager.rs（activation/XML 展开）。

    场景: 会话子组件已测
      当 扫描会话子组件测试
      那么 模型与工具管理器有单测

  场景大纲: 测试分层归属推进
    假如 待测目标处于 <from>，覆盖范围为 <layer>
    当 执行 <event>
    那么 测试归属进入 <to>

    例子:
      | from     | layer  | event        | to          |
      | 未分层   | 端到端 | 判定分层     | 归BDD      |
      | 未分层   | 纯逻辑 | 判定纯逻辑分层 | 归单元    |
      | 归BDD    | 端到端 | 重复覆盖纯逻辑 | 已拒绝    |
      | 归单元   | 纯逻辑 | 补关键路径   | 已覆盖      |
      | 归单元   | 纯逻辑 | 补序列化往返 | 已覆盖      |
      | 已覆盖   | 纯逻辑 | 新增分支     | 未分层      |
      | 已拒绝   | 端到端 | 撤销重复用例 | 未分层      |
      | 归BDD    | 端到端 | 新增分支     | 未分层      |
