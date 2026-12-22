---
brief: "门禁 just qa / just qa-quick（scripts/check_*.py 接线 / prek 两档快闸 / 何时该加检查）"
---

# 质量门禁（`just qa` 及其纪律）

命令入口见根 `AGENTS.md`「命令与验证」。组成以 `justfile` 的 `qa-quick` / `qa` 为 SSOT，本文件只讲纪律与边界，不复述清单。

## 门禁纪律（MUST）

1. **一个全量门禁，名字叫 `qa`**。CI 只调 `just qa`，本地 `just qa` 与 CI 绿含义相同。不设 `check` / `ci` 之类别名——别名让全量矩阵听起来廉价。
2. **快慢按实测耗时分组，不按层次讲故事**：不触发 cargo 编译的秒级步骤进 `qa-quick`；编译级步骤（clippy / 测试 / doc）进 `qa`。
3. **`qa` 包含 `qa-quick`，且不重复**：`qa` 以依赖引入快集合，自身只列慢步骤。
4. **`scripts/check_*.py` 经 glob 接线进 `just checks`**：新增脚本自动加入，无需登记，因此机制上不可能「写了检查忘了接线」。
5. **快闸住 `prek.toml`，分两个 hook stage**，每个 hook 调一个 `just` recipe（recipe 是唯一实现）。`pre-commit` 跑文件卫生、提交信息规范与 `fmt`（**写入式**：prek 检测到改写即中止 commit，修复留工作区）；`pre-push` 兜住 `checks` 与 `spec-validate`。**慢步骤 MUST NOT 进钩子**——只属 `just qa`。
6. **`just qa-quick` 显式跑两档**（`prek run --all-files` 默认只跑当前 stage）。

## 分层

| 入口 | 何时 | 量级（warm） |
|---|---|---|
| commit 钩子 | 每次 `git commit` | 亚秒级；文件卫生 + 提交信息 + `fmt` 写入 |
| push 钩子 | 每次 `git push` | 秒级；`checks` + `spec-validate` |
| `just qa-quick` | 手动快闸 / CI | 秒级；显式跑两档 |
| `just qa` | 开 PR 前 | 分钟级；含 clippy、workspace 测试、doc |

**不删除任何检查**：每个检查至少在一层全量执行。两档按耗时切分，不看重要性——慢检查不是不重要，只是不该挡在每次提交前面。

## 加检查的门槛

新检查必须能回答「它在机械上防住了一个已发生的、代码 review 抓不住的错误」。做不到就别加：

- 只收**机械可判定**的规则（依赖边、禁用 API、文件命名），不收风格偏好。
- 只收**会真红**的规则。加进来却长期绿的检查是噪声，会被整体关掉。
- 事故沉淀：若脚本源自一次真实事故（而非假设），在 docstring 记录案例，让防护可追溯。
- 一次性探针不进门禁；重复使用才升级。

## 环境

新机器先 `just setup`（python env + git hooks）。仓库 Python 工具统一 `uv run` 执行（`pyproject.toml` 的 `requires-python >= 3.11`），不写裸 `python3`。

## SDD validate

`just spec-validate` 跑 `llman-sdd validate --all --strict` 与 `--anchors --strict`，挂在 pre-push。收口证据要求见 `llmanspec/AGENTS.md`。
