# language: zh-CN
# purpose: BDD 测试框架经 rstest-bdd 把 feature 场景绑定到步骤定义并全量执行。
@flow
功能: test-bdd

  @req:r37
  规则: BDD 全量通过
    BDD 场景集 须保持全量通过（cargo test --test bdd）；未实现的孤儿 feature 须移除而非保留为债务，其行为由对应模块单测 / harness 覆盖。产品 TUI 交互护栏 须由 harness/单测与 live app-tui-* feature 共同覆盖。

    场景: BDD套件全量接线
      当 读取 BDD 套件接线
      那么 全量通过且无孤儿 feature
  @req:r1811
  规则: server-integration-scenarios
    BDD 测试套件 须含 server.feature（server 启动、health check、prompt 提交、event streaming、shutdown）与 approval.feature（经 reverse RPC 的工具审批往返）的步骤定义。

    场景: 服务端集成场景已绑
      当 读取 server 集成场景清单
      那么 含启动与健康与提交与流式
  @req:r1812
  规则: rstest-bdd-current
    仓库 须使用 crates.io 当前 rstest-bdd / rstest-bdd-macros 兼容最新 beta；既有核心 BDD 场景 须在升级后仍全部通过。

    场景: rstestBDD当前
      当 读取 BDD 依赖版本
      那么 使用 crates.io 当前版本
  @req:r1813
  规则: Partitioned live feature BDD
    BDD 场景 须支持在 live llmanspec/specs/<capability>/<capability>.feature 中以 @req 绑定 requirement，并由 tests/bdd/ 下的 #[scenario(path=..., name=<scenario.id>)] 消费；场景标题 须等于 scenario.id；该链路 须与现有 tests/bdd/ 手写链路并存，互不干扰。可执行 GWT 写在 .feature；架构/静态断言留在 spec.toon（feature:false）并由单测覆盖。不得依赖已移除的 solidify / feature.delta。

    场景: 在线feature分区已绑
      当 读取 BDD 绑定机制
      那么 经 @req 绑定且支持 live 分区
  @req:r1814
  规则: 配置 BDD 分层
    配置加载行为（三层合并、模型/provider 解析、ConfigValue 插值、默认值）须由 infra 层配置与 settings 的单元测试覆盖，不得保留无 step 实现的孤儿 feature 作为 BDD 债务。

    场景: 配置行为单测覆盖
      当 读取配置行为测试分层
      那么 由 infra 单测覆盖

  @req:r1913
  规则: BDD 独立测试目标承载
    BDD 场景 须由独立集成测试目标承载（tests/bdd.rs，经 cargo test --test bdd 全量执行），不得以 lib 测试配置 mod bdd 挂回（编译隔离：BDD 曾占 lib 测试编译 ≈53%，独立 target 后 lib 测试编译回落到 ≈20s）。

    场景: BDD隔离目标已绑
      当 读取 BDD 挂载接线
      那么 独立测试目标承载且未挂 lib

  场景大纲: 场景绑定推进
    假如 场景处于 <from>，场景来源为 <source>
    当 执行 <event>
    那么 场景进入 <to>

    例子:
      | from     | source | event        | to          |
      | 未绑定   | 手写   | 写入步骤定义 | 已绑定      |
      | 未绑定   | 在线   | 写入req绑定  | 已绑定      |
      | 已绑定   | 在线   | 运行BDD套件  | 已通过      |
      | 已绑定   | 手写   | 运行手写套件 | 已通过      |
      | 已通过   | 在线   | 改写场景步骤 | 未绑定      |
      | 未绑定   | 在线   | 检出孤儿场景 | 已移除      |
      | 已移除   | 在线   | 补写步骤定义 | 已绑定      |
      | 已通过   | 手写   | 检出孤儿场景 | 已移除      |
      | 已移除   | 手写   | 补写手写步骤 | 已绑定      |
