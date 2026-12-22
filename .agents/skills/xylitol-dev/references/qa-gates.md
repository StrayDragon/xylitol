---
brief: "门禁两级分层（Layer 1 qa-quick + test-changed / Layer 2 qa）、scripts/check_*.py 接线、prek 两档、何时该加检查"
---

# 质量门禁（两级分层及其纪律）

命令入口见根 `AGENTS.md`「命令与验证」。组成以 `justfile` 为 SSOT，本文件只讲纪律与边界，不复述清单。

## 两级分层

| 级别 | 入口 | 目标 | 量级 |
|---|---|---|---|
| **Layer 1** 内环 | `just qa-quick` | 提交前就红：静态规则 + 格式 + spec 结构 | 亚秒到秒 |
| **Layer 1** 增量 | `just test-changed` | 改完一处立刻知道破了没有 | 秒到十秒 |
| **Layer 2** 终闸 | `just qa` | 权威矩阵：快闸 + 编译级全量 | 分钟 |

铁律：

1. **一个全量门禁，名字叫 `qa`**。CI 只调它，本地绿与 CI 绿含义相同。不设 `check` / `ci` 之类别名——别名让全量矩阵听起来廉价。
2. **快慢按实测耗时切，不按层次讲故事**。不触发编译的进 `qa-quick`；编译级（clippy / 测试 / doc）进 `qa`。
3. **`qa` 包含 `qa-quick` 且不重复**：以依赖引入快集合，自身只列慢步骤。顺序是先快后慢、doc 最后，让坏提交便宜地失败。
4. **`qa-quick` 住 `prek.toml`，分两个 hook stage**，每个 hook 调一个 `just` recipe（recipe 是唯一实现）。`pre-commit` 跑文件卫生、提交信息规范与 `fmt`（**写入式**：prek 检测到改写即中止 commit，修复留工作区）；`pre-push` 兜住 `static` 与 `spec-validate`。**编译级 MUST NOT 进钩子**。
5. **`just qa-quick` 显式跑两档**（`prek run --all-files` 默认只跑当前 stage）。
6. **`test-changed` 不是门禁**：它按 diff 选 crate，遇 workspace 级改动（manifest / toolchain / scripts / specs / CI / app）只提示转 `qa`，不自动升级成分钟级全量。

## 三个静态检查的分工

| 脚本 | 卡什么 |
|---|---|
| `check_crate_graph.py` | 3 条依赖铁律：契约层零反向依赖、`rutis` 只在组合根、`nsh-*` 只在 `app/` 与入口挂载层 |
| `check_test_discipline.py` | 测试不污染进程环境、不写死 `/tmp`、不用 `thread::sleep` |
| `check_uncomment.py` | 新增行上的注释不复述代码（`--changed-lines`，只判本分支新增） |

`check_*.py` 经 `just static` 的 glob 接线，新增脚本自动加入，机制上不可能「写了检查忘了接线」。

## 注释卫生（uncomment）

- 只跑 `--check --changed-lines`，绝不重写工作区，也绝不报告历史注释。
- 承载理由的注释（约束、事故、为何不是显而易见写法）在上一行加 `~keep`。
- 策略与排除清单 SSOT 是根 `.uncomment.toml`；`remove_docs = false`，文档注释与 docstring 不受该闸管辖（它们是文档，不是复述）。

## 加检查的门槛

新检查必须能回答「它在机械上防住了一个已发生的、代码 review 抓不住的错误」。做不到就别加：

- 只收**机械可判定**的规则（依赖边、禁用 API、文件命名），不收风格偏好。
- 只收**会真红**的规则。加进来却长期绿的检查是噪声，会被整体关掉。
- 事故沉淀：若脚本源自一次真实事故（而非假设），在 docstring 记录案例，让防护可追溯。
- 一次性探针不进门禁；重复使用才升级。

## 环境

新机器先 `just setup`（python env + git hooks）。仓库 Python 工具统一 `uv run` 执行（`pyproject.toml` 的 `requires-python >= 3.11`），不写裸 `python3`。`uncomment` 需在 PATH（`cargo install uncomment`）。

## SDD validate

`just spec-validate` 跑 `llman-sdd validate --all --strict` 与 `--anchors --strict`，挂在 pre-push。本项目无 BDD runner（T0 是 0 步图大纲），所以不配 `check_command`。收口证据要求见 `llmanspec/AGENTS.md`。

## CI 编排

CI 按层拆 job 并行：`static`（Layer 1 静态）→ `qa`（Layer 2，`needs: static`）；`test-changed` 与 `app`（nsh check/test）并行跑，不阻塞终闸。nsh 单独成 job，因为 nsh CLI 不是 Rust 工具链的一部分。
