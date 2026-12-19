<!-- LLMANSPEC:START -->

<!-- 由 `llman-sdd init [--update]` 自动维护 -->

> `llman-sdd` 是本项目 SDD 工作流 CLI，以 `llmanspec/` 承载项目定理、高层规格、术语表与变更规划，并按场景加载 `llman-sdd-*` 技能。

## 最高优先级：项目定理（人类维护，只读）

- **严格只读**：`llmanspec/theorems/` 存放由人类独占维护的硬不变量。**严禁**修改、删除、解锁、绕过其中文件，或非交互调用定理写命令。
- **动手前先查**：规划、立项与改码前运行 `llman-sdd theorem list` 扫描全量索引；命中作用域或语义时运行 `llman-sdd theorem show <id>` 或直读 `.yaml`；校验运行 `llman-sdd theorem check --deny-changes --run-verify`。
- **冲突停机协议**：规划、规格或实现与 `severity: hard` 定理冲突时，**立即停工**并向人类报告定理 `id`、原文、冲突点与可选方案，等待裁决（人类如需调整可执行 `llman-sdd theorem edit <id>`）。
- **默认分支禁写规格**：任何 `llmanspec/specs/` 改动必须在非默认特性分支完成并提交。

## 任务分流与资产路由

| 场景 | 动作与对应技能 |
| --- | --- |
| 日常小改 / 单点修复 | 核对未违背定理与已有 `specs/` 后直接编码测试，无需立项；注释保持克制（不滥用 `~keep` 与 lint 抑制） |
| 核心状态、主流程、多条件规则矩阵或老项目梳理 | 走 `llman-sdd-specs` 以 `@state`/`@flow`/`@decision_table` 先图后码，经人类在 Studio 确认后再大规模编码 |
| 跨会话、多任务 `depends_on` 或栈式分支 | 走 `llman-sdd-change` 在 `llmanspec/changes/<id>/` 自由规划并绑定 `sdd/` 分支 |
| Studio 草稿协商、评论修订或代码漂移对账 | 走 `llman-sdd-studio` |
| 非平凡改动合入前核验 | 走 `llman-sdd-review` 派发独立只读裁判（严禁选手自审）；批量自治仅在人类手动触发时走 `llman-sdd-autopilot` |

- **受控目录指引（`llmanspec/**/AGENTS.md`）**：进入对应目录或涉及相关概念时，**主动查阅目录内 `AGENTS.md`**（兼容不会自动加载子目录文件的宿主）：
  - 常驻：`llmanspec/specs/`（行为与图谱锚点）、`llmanspec/changes/`（活跃规划工作区）
  - 按需（目录存在时生效）：`llmanspec/changes_deferred/`（延后提案，移动目录即延后）、`llmanspec/glossary/`（项目术语表，`llman-sdd glossary init` 初始化）、`llmanspec/theorems/`（项目定理）
- **显式术语记号 `[[术语]]`**：输入或文档出现 `[[词]]` 时，先运行 `llman-sdd glossary show <词>` 或 `llman-sdd glossary list` 确认项目定义与 `not` 排除边界再作答；存在 `llmanspec/glossary/` 时规划前宜先跑一次 `llman-sdd glossary list`。
- **llman-sdd 内置术语词扩展**：仅 `@state`/`@flow`/`@decision_table`/`@nodes` 为受控图谱标签；[[图谱标签]] 与 [[锚点标签]] 同属 [[规格标签]]，细则见 `llman-sdd-specs` 技能的图方言参考。
- **稳定锚点原则**：控制面资产（`specs/`、`theorems/`、`glossary/`）优先指向包/目录边界、`@req` 锚点或稳定 CLI 入口，不硬编码易碎的内部实现叶子文件名。

## 收尾门禁与输出铁律

1. **编辑与验证串行**：编辑落盘后再执行验证，不并行混跑。
2. **真实门禁证据**：全量验收须显式执行 `llman-sdd validate --check`（缺省仅结构门），并保留真实输出。
3. **独立裁判**：非平凡改动必经 `llman-sdd-review` 独立只读复验，优先排查项目定理语义违背。
4. **遵循 CLI 动态信号**：完整阅读并遵循命令输出中的 `[hint]`、`[NOTE]`、`[WARNING]` 指引。
<!-- LLMANSPEC:END -->

# 包实例例外（xylitol-official-plugin-provider-openai）

- 行为合约 SSOT 在本目录 `specs/`。根 `llmanspec/changes/<id>` 绑定的是根实例；不要在本包再建 `changes/<id>/specs/`。
- 根 change 可标 `needs_specs_change: false`（根 `llmanspec/specs/` 无落地），本包 live `.feature` 仍须在绑定分支改并提交。
- 在包根跑 `llman-sdd validate --specs --directory plugins/xylitol-official-plugin-provider-openai --strict`；根实例看不到 `provider-openai` / `provider-openai-accounting` capability。
- 本实例 `validate --strict` 与根实例同口径：feature 头只用 `# language:` 与 `# purpose:`；`# capability:` / `# scope:` / `# reviewed-through:` 自 0.10 起为惰性注释，不得再写。
