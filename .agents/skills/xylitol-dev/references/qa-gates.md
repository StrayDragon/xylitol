---
brief: "门禁 just qa / just qa-quick / just qa-e2e（scripts/check_*.py 接线 / 版本命名闸 / prek 承载快闸 / 复杂度门禁 cccc / 元门禁）"
---

# 质量门禁（`just qa` 及其纪律）

命令入口见根 `AGENTS.md`「命令与验证」。各层组成以 `justfile` 的 `qa-quick` / `qa` / `qa-e2e` 为 SSOT；门禁结构由 `scripts/check_qa_gate.py` 验证；CI job 与 E2E 触发以 `.github/workflows/` 为准。本文件只讲纪律与边界，不复述组成清单。

## 门禁纪律（MUST）

1. **一个全量门禁，名字叫 `qa`**。CI 只调 `just qa`（及其拆分的子 recipe），本地 `just qa` 与 CI 绿含义相同。不设 `check` / `ci` 之类的别名——别名让全量矩阵听起来廉价，是认知债。
2. **快慢按实测耗时分组，不按「层次」讲故事**：单步 warm 耗时 < 5s 且不触发 cargo 编译的进 `qa-quick`；其余进 `qa` 的慢集合。分组阈值以本文件与 `scripts/check_qa_gate.py` 的断言为准，改组成先量再改。
3. **`qa` 包含 `qa-quick`，且不重复**：`qa` 以 `(qa-quick verbosity)` 依赖引入快集合，自身只列慢步骤。把快步骤内联回 `qa` 会被 `check_qa_gate.py` 判红。
4. **非变更门禁脚本 `scripts/check_*.py` MUST 经 wiring 进 `qa`**；维护脚本不进门禁。检查脚本组保持 glob 形态；「写了检查忘了接线」由 `qa-check-scripts-wired` 解析 justfile 兜住。
5. **快闸住在 `prek.toml`，分两个 hook stage**：每个 hook 调一个 `just` recipe（recipe 仍是唯一实现）。`pre-commit` 跑 `qa-fmt-write`（**写入式**：prek 检测到改写即中止 commit，修复留工作区，`git add` 后重试）与毫秒级只读检查；`pre-push` 兜住秒级只读（`scripts/check_*.py` / spec validate）。**`just qa-quick` 显式跑两档**（`prek run --all-files` 默认只跑当前 stage）。**慢步骤（clippy / 测试 / doc）MUST NOT 进钩子**——只属 `just qa`，用只读的 `qa-fmt-check`。清单由 `check_qa_gate.py` 的 `check_prek` 钉住。
6. **push 一致性由 CI 兜底**。`git lfs install --local` 先写 `pre-push`，`prek install` 再把它迁成 `pre-push.legacy` 并链式执行——LFS 与快闸都跑；`just setup` 按此顺序。
7. 跳过机制（`XYLITOL_SKIP_CHECKS`）只跳过与本次变更无关的脚本；可用范围与 CI 默认值以 justfile / workflow 为准。

## 分层

| 入口 | 何时 | 耗时量级（warm） |
|---|---|---|
| commit 钩子 | 每次 `git commit` | 约 1.7s；`cargo fmt` 写入 + palette / cccc / 脚本接线 / 图锚点 |
| push 钩子 | 每次 `git push` | 约 3.5s；commit 档 + `scripts/check_*.py` / spec validate |
| `just qa-quick` | 手动全量快闸 / CI `static` | 约 5.3s；显式跑两档 |
| `just qa` | push 前 / 开 PR / `change archive` | 分钟级；含 clippy、workspace 测试、TUI 包测、doc |
| `just qa-e2e` | 需要真终端（PTY / tmux） | `qa` + E2E |
| CI | push / PR | 调 `just qa` 的拆分 job 并行；并集须覆盖 `qa` |

**不删除任何检查**：每个检查至少在一层全量执行。两档钩子按耗时切分，不看重要性——慢检查不是不重要，只是不该挡在每次提交前面。

内环入口 `test-changed` / `test-pkg` / `test-bdd` 都**不是门禁**；root 级改动只提示转 `just qa`。

## 环境

新机器先 `just setup`（hooks、LFS、可选 cccc 进 `.tools/`）；需 `uv` 提供仓库 Python 解释器（`pyproject.toml` 的 `requires-python >= 3.11`，`uv run` 首次调用自动建 `.venv`）。缺 `cccc-rs` 时 `qa-check-complexity` 会 `cargo install cccc-rs-cli`（pin 见 justfile）。其它缺工具在第一次触发对应 recipe 时失败，按报错补。配置 schema 产物 `configs/config.schema.json` 由 `just gen-config-schema` 从插件 section 注册表生成（**勿**直接手改产物）。

## 复杂度门禁

- **TUI 端（HARD，cccc）**：产品 TUI 入口协调者经 `just qa-check-complexity` 卡 cognitive / cyclomatic；阈值与入口名单以 `justfile` 为准，cargo-crap 不替代（无 cognitive）。
- **质量雷达、CRAP 与单包入口**：以 `justfile`、`.cargo-crap.toml` 与 workflow 为准。
- **分工**：cccc 保留 HARD（认知维度不可替代），CRAP 管覆盖与复杂度及重复。详见 `src/AGENTS.md`「复杂度与体量」。

## 内环（非门禁）

内环工具入口以 `justfile` 为准；只服务本地反馈，push/PR 仍跑全量 `just qa`。增量测试用 `just test-changed`（按 diff 选包）；明确知道目标包时用 `just test-pkg <crate>`；只动 BDD 场景时用 `just test-bdd`。三者都不自动升级成 workspace 全量——要全量就显式 `just qa`。

## E2E CI（非阻塞）

TUI E2E 的触发、安装与启动窗以 `.github/workflows/tui-e2e.yaml` 为准。**不加入 required checks**；先观察 flaky，再决定是否升级为阻塞。本地仍用 `just qa-e2e`（含 `just qa`）。TUI 四层验证方法论以 `package-tui-testing` 与 `xylitol-dev` 的 `tui-harness` reference 为 SSOT；本文件只定义门禁入口。

## SDD validate 分层

`just qa` 的 spec 校验为宽松模式；`just sdd` 与 `llman-sdd change archive` 为 strict；harness 命令以 `llmanspec/config.yaml` 为准。收口证据要求见 `llmanspec/AGENTS.md`。archive 的 harness 与刚跑过的 `just qa` 可能重复，证据复用讨论见 llman-sdd#16。

## 元门禁（为什么「检查必被接线」）

`qa-check-scripts-wired` 用脚本解析 `justfile` 自身，强制 `qa-quick` 必须调用检查脚本组、且检查组必须保持 glob 形态——**给门禁自身上的门禁**。新增检查脚本时无需手工登记，机制上不可能「写了检查忘了接线」。

**从事故沉淀自动化**：新增 `scripts/check_*.py` 时，若源自一次真实事故（而非假设），在脚本 docstring 记录案例，让防护可追溯、可理解。

## 版本命名闸（只读）

- `scripts/check_no_version_names.py` 由 `qa-check-scripts` glob 接线；扫描范围、白名单与识别规则以脚本为 SSOT。
- 处理：改为语义名；协议版本只经 `PROTOCOL_VERSION` 与 `host.describe` 协商。

## 命令收敛闸（只读）

- `scripts/check_command_convergence.py` 由 `qa-check-scripts` glob 接线，卡四类「绕开统一入口的验证命令」：workflow 的 `run:` 块直接调 `cargo test/nextest/clippy/doc/build`；`llmanspec/config.yaml` 的 `check_command` / `check_dangling_bdd_command` 不调 `just`；包级 justfile 重述 workspace 级验证；仓库 Python 工具（`scripts/`、`tests/support/`）用裸 `python3` 而非 `uv run`。
- 判据是「可执行面」：workflow / harness 配置 / justfile。散文（AGENTS、skill、`.feature`）可以描述命令，不在扫描范围。
- 修法：把命令搬进根 justfile 的 recipe，调用点改为 `just <recipe>`。CI 与 SDD harness 与本地跑的是同一份 recipe，flag 只有一处真源。

## Python 执行（uv）

- 根 `pyproject.toml` 声明 `requires-python >= 3.11` 与空依赖（`scripts/` 只依赖标准库）；`uv run` 据此提供解释器，`justfile` 的 `XYLITOL_PY := "uv run python"` 是唯一入口。
- 带第三方依赖的脚本用 PEP 723 内联元数据（先例 `tests/support/mcp_stateful_fixture.py` 的 `# /// script`），`uv run` 直接解析，不需要额外的 requirements 文件。
- Rust 测试 spawn 仓库脚本走 `uv run python <script>`（`tests/bdd/helpers.rs` 的 `repo_script`），不自己发现 `python3`。MCP stdio fixture 也以 `uv run python` 作 `command`，与生产路径同源。
- `tools/eval` 是独立 uv 项目（自有 `pyproject.toml` / `uv.lock`），按 `just eval-test` 进入其环境，不并入根项目。

## 注释闸（uncomment，只读）

- `scripts/check_uncomment.py` 只跑 `uncomment --check --changed-lines`（基准由 `UNCOMMENT_BASE` / `origin/HEAD` / `main` 决定）；禁止在 `just qa` 里删除或 `lint --fix`，避免污染工作区。
- 策略与保留规则 SSOT：根目录 `.uncomment.toml`；跳过用 `XYLITOL_SKIP_UNCOMMENT=1`，CI 需 `fetch-depth: 0`。
