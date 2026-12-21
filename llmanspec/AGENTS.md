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

change/spec 的命名、ID、依赖、原子性、语言。架构事实（分层、seam、Xy\*）真源在
`src/AGENTS.md`，不在此重复；BDD 配置真源在 `llmanspec/config.yaml` 的 `specs:` 段。

> 写作原则：只写稳定规则与硬约束（有 specs/changes 代码事实支撑）。进度、当前 active
> 清单、行数等易腐内容不写——查 `llman-sdd list` / `llman-sdd show`。

## Artifact 规则

### proposal（Change Proposal Frontmatter SSOT）

- Change ID 格式：`c{priority}-{verb}-{subject}`（可选机读化：`llmanspec/config.yaml` 的 `change_id.pattern` / `change_id.template`；未配置时行为与现状一致）。
  - `verb` 取 `add` / `update` / `remove` / `refactor` / `fix`（新 change 五选一；冻结档案存在历史 verb，不作范本）。
  - `priority` 为整数，建议用 5 的倍数（c05/c10/c1200）预留加塞间隙，非强制；需要插队时直接占用相邻空位。priority 必须唯一。预览下一个可用号：`llman-sdd change next-id`；`change new --from <id> --dry-run` 只渲染 id 不落盘。
- priority 是建议性排序：实际执行先沿 `depends_on` 依赖边，priority 仅作并列时的 tiebreaker。
- frontmatter：每个 `proposal.md` 必须含 YAML frontmatter。合法字段以 `llman-sdd` 工具 schema 为准：`title`（非空概念式标题，必填）/ `depends_on`（list，无依赖用 `[]`）/ `blocks` / `branch` / `base_branch` / `base_sha` / `needs_specs_change`；`status`、`priority`、`author` 等集外字段会被 `llman-sdd validate` 拒绝。`needs_specs_change` 缺省 true（写 false = 本 change 免 landing specs）。
- 依赖门禁：`depends_on` 引用的 change 全部收口（目录删除，历史留在 git）前，本 change 不可 apply。引用不存在的 change = 校验错误，STOP。
- 原子性：每个 change 独立可校验、可收口。

### spec（capability 命名）

- spec 目录名即 capability：领域名词、kebab-case，描述 WHAT（不写动作）。例：`runtime-config`（非 add-config）、`agent-runtime`（非 add-agent-loop）、`user-experience`。
- capability 前缀按 crate（normative；既有 `app-*` / `agent-*` / `infra-*` 名可并存）：

| 前缀 | 落点 |
|---|---|
| `package-tui-*` | `crates/xylitol-tui` |
| `provider-openai*` | `plugins/xylitol-official-plugin-provider-openai`（OpenAI 方言 + 共享 BDD；Anthropic 方言在 `plugins/xylitol-official-plugin-provider-anthropic`） |
| `app-tui-*` | `crates/xylitol-app-tui`（可多 capability，不把新产品合约堆进单体 `app-tui`） |
| `agent-*` / `runtime-*` / `domain-*` | `crates/xylitol-runtime` |
| `infra-*` | 官方插件（`plugins/xylitol-official-plugin-*`）与根包接线 |
| `protocol-*` | `crates/xylitol-plugin-sdk`（词表）/ `crates/xylitol-protocol`（信封） |
| `server-*` | `crates/xylitol-serve` |
| `cli-*` | 根包 `xylitol` CLI |
| `test-*` | 测试基础设施（BDD harness、fake provider、qa gate） |
| `workspace-*` / `build-*` / `layer-*` / `user-*` / `architecture` | 仓库 meta / 跨层 |

### tasks

- 单 task 拆分上限约 2 小时。
- purpose-draft change 可只交付 `proposal.md`（frontmatter 不写 `status`，该字段会被 validate 拒绝；stage 由工件自动判定）；apply 前须 promote 为完整工件（specs + tasks）。

### research（change 附属调研）

- 临时 / change 作用域调研（选型对照、一手摘录、仅对本 change propose/design 有意义、易随决策过期）必须放在 `llmanspec/changes/<id>/research/<topic>.md`（随 change 收口进 git 历史）。
- 产出是 Change 文档，不是 live specs；关键结论宜摘要回写 `proposal.md`「Further Notes」（附文件指针）。
- 跨 change 仍常引用的耐久底稿：留在已收口 change 的 `research/`（历史在 git）或 `llmanspec/changes_deferred/<id>/research/`；不得在仓外平行文档树堆笔记。

## 语言

- spec 的 `purpose` / requirement statement / scenario 步骤必须中文；技术标识符（类型名、路径、命令、req_id）保留英文。`规则:` 标题用中文标准词写需求句，存量英文 kebab 标题随触清。嵌套 `场景:` 名写这一例在测什么的独立中文名；不得英文 kebab，不得复制规则标题。
- 单轨 feature-as-spec：每个 capability 恰好一个 live `.feature` 文件，validate 只读取 `.feature`；目录形态 `llmanspec/specs/<capability>/<capability>.feature` 为主，工具兼容扁平 `llmanspec/specs/<capability>.feature`。文件头部注释 `# language:` 与 `# purpose:` 必备。
- 场景语义完整格式以 `llman-sdd-specs` skill 为 SSOT：
  - `@req:<id>` 挂 `规则:` 块头，是全局唯一需求句柄（validate 查重）。
  - 嵌套 `场景:`（假如/当/那么）是可执行示例，由 `tests/bdd` 的 `#[scenario]` 按精确名与步骤文本绑定。
  - 无嵌套场景即裸规则（review `pending` 计量）；只有无法程序化表达的需求才保留，理由记 proposal / design。
  - 增删改既有 `规则:` 块走 WARNING 报告制，不阻断 validate / `change archive` / `change diff`；控制点 = git 分支对比 + `llman-sdd review` / `change diff`。
- 情态动词词表（对齐 STC 简明技术中文词表强度词条）：约束 statement 用中文情态——要求 `必须`，否定 `不得` / `禁止`，推荐 `宜`；避免 `应` / `应当` / `应该` / `务必` / `一定要`。英文 MUST/SHALL/SHOULD 不用于中文陈述（引用原文、技术标识符除外），存量随触清。
- `背景:`（Background）必须紧跟 `功能:` 行（中间不得有空行）——rstest-bdd 才会执行其步骤。
- 在非默认 feature 分支直接编辑 live `.feature`，随后 `llman-sdd change start`、`llman-sdd change archive`（收口行为见「archive 提交序」）。禁止 `solidify`、`change delta`、新建 `*.feature.delta.toon`。

## 版本化命名

- 线协议与代码标识符的版本后缀、capability / scenario / 步骤文本的版本标签由 `scripts/check_no_version_names.py` 卡；扫描范围、白名单与例外以脚本为 SSOT。
- 协议版本只用 `PROTOCOL_VERSION` 整数经 `host.describe` 宣告（具体值以 `xylitol-protocol` 代码为准，不在文档内记录）；字段级演进走可选字段与 `Unknown` 降级，不靠版本号分叉。

## spec 约束层级（产品级优先）

- requirement statement 必须描述产品可观察行为 / 数据契约（WHAT），中文；禁止硬约束代码组织：具体路径、文件/模块名、类型名、行数、方法归属、迁移清单。
- 例外——大的组织方向可保留：分层依赖方向、适配器边界、crate 边界、组合根职责、跨端同源（如产品 slash SSOT）。
- 代码组织演进（重构、改名、移动）不要求改 spec；spec 只随产品行为变化而变。
- 已删除对象的引用条款随删除一并清理，不保留「防复活」清单（除非有真实回归风险）。

## spec 维护（产品级同步，直接编辑）

- 因代码组织演进导致 spec 过期（主语/路径/迁移条款）：直接编辑 live `.feature` 并直接 commit，免 change 生命周期（无需 `change start` / `change archive`）。
- 新增/变更产品行为仍走标准 change 流程（propose、apply、verify、archive）。
- 直接编辑仍必须过结构门禁：`llman-sdd validate <cap>`（或 `--all`，BDD-on 下含 runner check）与相关 BDD 测试绿。
- 删除 req 时同步清理：`.feature` 的规则块与 `@req:` 验收场景、`tests/bdd` 的 scenario binding。

## change 操作门禁

### archive 提交序（必须知悉）

闭环收口用 `change archive`：

1. 实现 live specs + 代码，并在绑定分支上提交（收口要求干净工作区，没有 `--force`）。
2. `llman-sdd change archive <id> [--no-check]`；change archive 自动完成：合并进基准分支（缺省 squash，目标分支单一收口 commit）、删除 change 目录（历史留在 git）、清理下游 `depends_on`/`blocks` 引用并自动 restack 依赖方；冲突原子回滚。`--no-commit` 跳过自动提交（CI / hook 场景），`--dry-run` 只打印收口计划。

- 不得把脏树留给 `change archive`：先提交，再收口。
- 审计仍可用：`git diff base_sha..HEAD` + `branch`。
- 合并目标：`--into` 优先于 `base_branch`，再默认分支；合并方式 `--method` 优先于 `sdd.merge_method`（缺省 squash）。
- 合并目标已被其他 worktree 占用时：输出 WARNING + 手动命令指引，不回滚已完成的收口。
- 仅密封（merge + 删除目录）不收实现时用 `llman-sdd change archive <id>`；保留 feature 多 commit 历史可 `--method ff` 或配置 `sdd.merge_method: ff`。
- 结构门禁先跑：`llman-sdd validate <cap|change> --strict`（快，默认跳过 BDD 全量 harness）；再跑带 BDD 的全量 validate / `change archive`。

### 提交卫生

1. Draft 可独提或一批提：可从 GitHub feature request 等意向一次 `change new` 多个草案并 `chore(sdd): draft <topic>` 入库，不要求与实现同提。
2. 闭环收尾优先 `change archive`（单 `archive(sdd): <id>` auto commit），减少礼仪 commit。
3. 产品与流程分开：实现用 `feat` / `fix` / `refactor`；SDD 礼仪用 `chore(sdd):` / `docs(sdd):`。
4. 触碰生产代码的 change 收口必须附实跑证据：改动 `crates/`、`plugins/`、`src/`、`tests/` 非文档文件的 change，收口或闭环提交前必须实跑目标 crate 的 `just test-pkg <crate>`（全量 `just qa` 更佳），tasks 里勾选的「套件绿」不得替代实跑输出；测试同步拖欠会造成 main 红色窗口（先例：`c3347` 测试拖欠致 main 红，勘误见 git 历史中的 c3347 提案）。

### stage 四档

| stage | 工件 |
|---|---|
| `draft` | 仅 proposal |
| `designed` | proposal + design |
| `planned` | proposal + design + tasks |
| `full` | + 分支绑定（`change start`） |

已有 `proposal+design+tasks` 仍停在 `planned` 时：通常是分支未绑定，执行 `llman-sdd change start <id>`（默认分支上创建 `sdd/<id>`；其他本地分支则绑定当前检出；仅重绑用 `--force`）（不要新建 `changes/<id>/specs/`）；绑定后应为 `full`。

### depends_on

- `depends_on` 指向的 change 收口后仍可用原 `change_id`（目录删除，历史留在 git）；apply 前确认依赖已收口或本分支已落地其行为。

## changes_deferred（搁置提案）

`llmanspec/changes_deferred/` 收纳未启动的搁置提案（按 `<id>` 平铺）：

- 只放 proposal / design / tasks / research 等规划工件；禁止 `specs/`（spec landing 只发生在 propose 之后）。
- 启动实现 = 将目录迁回 `changes/<id>/`，再走 `change start`；`change archive` 收口后目录删除，历史留在 git。
- 阶段性清淤时对照 git 历史清点：已落地副本删除、已放弃提案删除、非现行格式的工件不留。

## 指针

- 架构 SSOT（分层、不变量、seam、Xy\*、Provider 适配）：`src/AGENTS.md`。
- 产品行为合约（现行需求全集）：`llmanspec/specs/`。
- 命令与测试：根 `AGENTS.md`「命令与验证」/「提交与测试」段。
- change 临时调研落点：上文「research（change 附属调研）」。
