# 仓库级 Agent 指南

XYlitol（命令 / crate：`xylitol`）是一个 coding agent 实现：Rust workspace，开发由 llman SDD 驱动。workspace crate 依赖边以 `scripts/check_crate_graph.py` 为验证入口；边界取舍见 `src/AGENTS.md`。

## 术语：三层词汇

session（会话）> turn（轮次）> step（模型调用周期 + 工具批）。提交边界一律写 turn（= 一次提交 = 一对 `AgentStart` / `AgentEnd`）；事件载体 `StepStart` / `StepEnd` / `step_index`，Settle 是 turn 收尾动作。

## 产品定调

个人开箱即用的 coding harness。第三方外进程插件最小切片已交付（plugins/bin 发现、describe 清单、命令委派、清单 mcp 声明与首用批准）；插件市场、签名、dylib、同进程静态链入未交付，不得写成现行必须。现行扩展入口 = 官方插件 + 配置 + MCP / shell hook + `plugins` 启停清单。

`xylitol-tui` 是源自 pi-tui 的独立 fork，不追平上游。

角色边界：端是 client（键、画、TTY）；模型 / 会话 / MCP / trust 是 host；跨进程走四象限 JSON-RPC 2.0 文本信封。Trust 门禁项目本地资源，工具开箱 allow-all；外进程插件 mcp 声明须首用批准，config 停用优先级最高。Loop 由官方插件经 rutis 生命周期参与，core 持 turn 边界、取消、权限终裁。未兑现方向跟踪 GitHub Issues（roadmap [#28](https://github.com/StrayDragon/xylitol/issues/28)、插件生态 [#29](https://github.com/StrayDragon/xylitol/issues/29)）；文档落点见 `xylitol-dev` skill `references/docs-loop.md`。

## 工作原则

- 目标不清先确认范围；改动聚焦，不顺手改无关代码。
- 代码是真值源；架构规则读 `src/AGENTS.md`；设计史查 git 历史（`git log -- llmanspec/changes/`）。
- 动代码前读相关代码，沿目录树遵循最近的 `AGENTS.md`。
- 黑话首现附标准词或英文；内部编号（`c####` / `ath##`）单独引用时带 12 字以内语义尾。
- 未交付方向不写成现行必须；移除即改写，不留墓碑。

## 开箱与配置后置

| 能力 | 开箱默认 | 配置后置 |
|---|---|---|
| 本机 Host | TUI 默认确保并 attach 本机监听（`server` feature 可关） | 显式 `xylitol serve` 常驻，默认回环 Basic 凭据门禁 |
| MCP / LSP / DAP / subagent / 外进程插件 | 未配置零装配，不 spawn 子进程 | 有配置才装配 |
| otel 与 fff 检索 | 默认开，可关 | — |

## 编码规则

- 排版交给 `just fmt` / `just lint`（`rustfmt.toml` / `.editorconfig`）；命名 snake_case 模块与函数，PascalCase 类型。
- 优先穷举类型 / 注册表，公共形状让 rust-analyzer 能跳转；不为对称性加 wrapper，不加无要求的兼容 shim。
- 线协议标识符按语义命名；协议版本只经 `PROTOCOL_VERSION` 与 `host.describe` 协商（命名闸 `scripts/check_no_version_names.py`）。
- `Xy*` 契约与外部库包装准则见 `src/AGENTS.md`「三层契约与 `Xy*`」。

## Provider 交付范围

交付 OpenAI 兼容与 Anthropic Messages 两族（OAuth 等纳入是显式决策）；业务只依赖 `XyModel`，该约束见项目定理 `business-depends-on-xy-model`（验证入口 `scripts/check_crate_graph.py`）。新兼容端 = 方言插件 / 配置。模型配置面是跨仓契约：`models.entries` 与 `thinking_level_map` 形状同时被 `StrayDragon/x-magpie` 的 `packages/xylitol` 连接器消费，改动须同步该连接器并跑其 `just check`。产品细则 `llmanspec/specs/infra-provider/`。

## 命令与验证

- 日常：`just setup` / `fmt` / `lint` / `test` / `test-tui`；提交前 `just qa-quick`（秒级）；全量 `just qa`；需要真终端再加 `just qa-e2e`。新机器先 `just setup`。
- 分级：`just qa-quick`（秒级，无编译）/ `just qa`（含 `qa-quick` 与编译级慢检查）/ `just qa-e2e`。CI 只调这几个 recipe（按 job 拆分并行），不在 workflow 里另拼命令。组成以 `justfile` 为 SSOT，纪律见 `xylitol-dev` skill `references/qa-gates.md`。
- `scripts/check_*.py` 的接线由 `qa-check-scripts-wired` 强制；维护脚本（`scripts/cleanup_*` 等）不进门禁。
- prek 钩子分两档：commit 跑 `cargo fmt` 写入 + 毫秒级检查（`just qa-quick` 显式跑两档），push 兜住 `scripts/check_*.py` / spec validate；慢检查（clippy / 测试 / doc）只在 `just qa`，不进钩子。
- 一次性探针只落 `scripts/lab_*.py`（或包 examples `lab_*`），直接 python 调用，不新增 just recipe；重复使用才升 skill / 门禁。
- 仓库 Python 工具（`scripts/` 与 `tests/support/`）统一 `uv run` 执行；解释器由根 `pyproject.toml` 的 `requires-python` 决定，不写裸 `python3`。`scripts/check_command_convergence.py` 卡此约定。

## Worktree 并行开发

- 同 crate 的不同 worktree 不得共用 `CARGO_TARGET_DIR`（fingerprint 不区分绝对路径）。
- Linux 链接走 mold；`-Zshare-generics` 与 mold 写在同一份 `.cargo/config.toml`。

## 提交与测试

- Conventional Commits；开 PR 前 `just qa`；PR 合并用 rebase，合并后本地 `main` 同步并删分支。
- 单轨 feature-as-spec、capability 命名、spec 约束层级见 `llmanspec/AGENTS.md`；不得使用 `solidify` / `change delta` / 新建 `*.feature.delta.toon`。
- 测试分层：BDD 管端到端编排；单测管纯数据 / 组件边界。细则见 `xylitol-dev` skill `references/test-layering.md`。
- 实现计划变更后写入 `llmanspec/`；读代码优先 `rg`。

## Skills

团队规范总入口是 `xylitol-dev`（门禁 / 测试分层 / 文档落点 / 提交协作 / 依赖 / 工具链 / TUI 验证 / 观测）；SDD 流程按 hub 分工（specs / studio / change / review / autopilot），命令行为见 `llmanspec/config.yaml`。skill 目录自动发现，勿在 AGENTS 维护清单。

## 编写与维护 AGENTS.md

`AGENTS.md` 是稳定操作边界，不是 README / 进度板：只收硬约束、稳定原则、宽泛索引（HOW 指针）。易腐细节以代码 / skill / spec 为 SSOT，此处至多留指针；移除即改写，不留「曾 / 已退役 / 原名」墓碑。落点：全仓规则进根；目录边界进该目录；多步 how-to 进 skill；临时笔记进 `_HANDOFF` / `*.tmp.md`；change 调研进 `llmanspec/changes/<id>/research/`。写法见 `xylitol-dev` skill `references/agents-authoring.md`。
