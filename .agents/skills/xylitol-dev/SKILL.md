---
name: xylitol-dev
description: >-
  xylitol 仓库的团队开发规范与工程方法总入口（不是产品 / 架构正文）。在本仓「按规范做事」先读本 skill，
  再按路由表读对应 reference。即使只说「这个改动该放哪」「日志怎么看」也应触发。

  以下相关内容也要触发（脚本生成，勿手改）：写或改 AGENTS.md（抗衰老 / 墓碑描述清理 / 项目 skills 同审 / 文档放哪层 / 写法正反例）；提交与 PR 卫生（Conventional Commits / archive(sdd) 收口 / 会话交接 handoff）；门禁两级分层 just qa / just qa-quick / just test-changed（scripts/check_*.py 接线 / prek 两档快闸 / 注释卫生 uncomment / 何时该加检查）；测试分层与 lab_ 试验命名（单测 / 集成 / 快照 / wire 契约 / 禁 thread::sleep 与环境污染）；工具链与依赖 bump（rustup / stable pin / MSRV rust-version / cargo update / worktree CARGO_TARGET_DIR）
---

# xylitol 团队开发规范（总入口 / 路由）

**边界**：本 skill 是团队**开发方法论**的单一内聚落点——门禁、测试分层、提交协作、工具链。代码架构不变量真源在根 `AGENTS.md`，产品行为合约在 `llmanspec/specs/`；本 skill **不复述**它们，只讲**怎么做**与**落点**。

## 先读顺序

1. 本文件（路由 + 硬原则）。
2. 按任务读下表对应 reference。
3. 要**产品 / 架构真值**时才去 `llmanspec/specs/` / 根 `AGENTS.md`。

## 路由表

| 任务 / 关键词 | 读 |
|---|---|
| 写 / 改 `AGENTS.md`、抗衰老纪律、墓碑描述清理 | `references/agents-authoring.md` |
| 跑门禁 `just qa` / `qa-quick` / `test-changed`、加 `scripts/check_*.py`、prek 两档 | `references/qa-gates.md` |
| 该写什么测试、测试分层、`lab_` 命名、禁 `thread::sleep` | `references/test-layering.md` |
| 提交信息、PR、会话交接 handoff | `references/commit-and-collab.md` |
| Rust 版本 pin、`rust-version`、`cargo update`、MSRV | `references/toolchain-bump.md` |

## 硬原则（in-scope MUST）

- **行为合约变更走 SDD**（propose、apply、verify、archive）：真源 `llmanspec/AGENTS.md`。纯代码组织演进导致 spec 过期则**直接编辑** live `.feature` 并直接 commit，仍 MUST 过 `llman-sdd validate --specs --strict`。
- **全量门禁 `just qa`**；门禁组成以 `justfile` 为 SSOT，勿在本 skill 内联枚举。
- **单一真值**：规则（稳定边界）进 `AGENTS.md`；how-to 进本 skill；行为合约进 `llmanspec/specs/`。同一事实只在一处写全，他处用指针。
- **提交** Conventional Commits。
- **试验**统一 `lab_` 前缀，不引入其他前缀。

## 家族与命名

本 skill 是团队开发方法论的**唯一**落点。新增团队 how-to 先进对应 reference；某 reference 撑大或触发面清晰独立时，才考虑提升为独立 skill。

**skill 之间不做横向引用**（跨 skill 指针易漂移）：需要的信息在本 skill 内用自己的 reference 承载；仓内文档（根 `AGENTS.md` / `llmanspec/`）可以指。

独立任务型 skill 的名字本身就是触发信号，不强套 `xylitol-dev-` 前缀。
