---
brief: "门禁 just qa / just qa-e2e（scripts/check_*.py 接线 / 版本命名闸 / prek 与 qa 正交 / 复杂度门禁 cccc / 元门禁）"
---

# 质量门禁（`just qa` 及其纪律）

命令入口见根 `AGENTS.md`「命令与验证」。各层组成以 `justfile` 的 `check-static` / `check-quick` / `qa` / `qa-e2e` 为 SSOT；门禁结构由 `scripts/check_qa_gate.py` 验证；层级选择以 `scripts/dev_plan.py` 为准；CI job 与 E2E 触发以 `.github/workflows/` 为准。本文件只讲纪律与边界，不复述组成清单。

## 门禁纪律（MUST）

1. **非变更门禁脚本 `scripts/check_*.py` MUST 经 wiring 进 `qa`**；维护脚本不进门禁。检查脚本组保持 glob 形态；「写了检查忘了接线」由 `qa-check-scripts-wired` 解析 justfile 兜住。
2. **prek 与 `just qa` 正交**：prek hook（任何 stage）只承担**文本 / 元数据卫生**（空白、EOF、私钥、大文件等）与 commit-msg 规约，保持轻量；cargo 级门禁（fmt / clippy / test / doc-test）**MUST NOT** 拆成独立 hook 进 prek。理由：hook 要快，cargo 门禁慢。
3. **push 一致性由 CI 兜底**（GitHub Actions），不用本地 hook 卡推送。LFS pre-push 由 git-lfs 原生 hook 负责（`just setup` 经 `git lfs install --local` 确保安装）。
4. `just qa` 是开发过程中的**手动门禁**，push 前跑不跑靠自觉；输出 verbosity 以 justfile 为准。
5. 跳过机制（`XYLITOL_SKIP_CHECKS`）只跳过与本次变更无关的脚本；可用范围与 CI 默认值以 justfile / workflow 为准。

## 分层（T0–T3）

门禁按「何时跑」分层，**不删除任何检查**：每个检查至少在一层全量执行，且合并前必跑该层。

| 层 | 入口 | 组成与时点 |
|---|---|---|
| T0 静态 | `just check-static` | 组成见 `justfile` 的 `check-static`；每次保存 / commit 前 |
| T1 内环 | `just check-quick` | 组成见 `justfile` 的 `check-quick` 与 `scripts/dev_plan.py`；每个改动批次后 |
| T2 全量 | `just qa` | 组成见 `justfile` 的 `qa`；push 前 / 开 PR / `change archive` |
| T3 深度 | `just qa-e2e` + CI-only | 组成见 `justfile` 的 `qa-e2e` 与 workflow；合并 main 后 / nightly / 发版 |

选择器 `scripts/dev_plan.py` 读当前 diff 得出包集合与层级；触发条件以脚本为准。它是内环工具，不是门禁。

预算是 warm 预算，不是硬上限；实测以本地输出为准。clippy 在 T1 也跑 workspace 全量：按包收窄会因 target/feature 选择不同而与全量给出相反结论。

CI 并行 job 与并集以 `.github/workflows/` 与 `justfile` 为准；job 组合并集须覆盖 `just qa`。

## 环境

新机器先 `just setup`（hooks、LFS、可选 cccc 进 `.tools/`）。缺 `cccc-rs` 时 `qa-check-complexity` 会 `cargo install cccc-rs-cli`（pin 见 justfile）。其它缺工具在第一次触发对应 recipe 时失败，按报错补。配置 schema 产物 `configs/config.schema.json` 由 `just gen-config-schema` 从插件 section 注册表生成（**勿**直接手改产物）。

## 复杂度门禁

- **TUI 端（HARD，cccc）**：产品 TUI 入口协调者经 `just qa-check-complexity` 卡 cognitive / cyclomatic；阈值与入口名单以 `justfile` 为准，cargo-crap 不替代（无 cognitive）。
- **质量雷达、CRAP 与单包入口**：以 `justfile`、`.cargo-crap.toml` 与 workflow 为准。
- **分工**：cccc 保留 HARD（认知维度不可替代），CRAP 管覆盖与复杂度及重复。详见 `src/AGENTS.md`「复杂度与体量」。

## 内环（非门禁）

内环工具入口以 `justfile` 为准；只服务本地反馈，push/PR 仍跑全量 `just qa`。

## E2E CI（非阻塞）

TUI E2E 的触发、安装与启动窗以 `.github/workflows/tui-e2e.yaml` 为准。**不加入 required checks**；先观察 flaky，再决定是否升级为阻塞。本地仍用 `just qa-e2e`（含 `just qa`）。TUI 四层验证方法论以 `package-tui-testing` 与 `xylitol-dev` 的 `tui-harness` reference 为 SSOT；本文件只定义门禁入口。

## SDD validate 分层

`just qa` 的 spec 校验为宽松模式；`just sdd` 与 `llman-sdd change archive` 为 strict；harness 命令以 `llmanspec/config.yaml` 为准。收口证据要求见 `llmanspec/AGENTS.md`。archive 的 harness 与刚跑过的 `just qa` 可能重复，证据复用讨论见 llman-sdd#16。

## 元门禁（为什么「检查必被接线」）

`qa-check-scripts-wired` 用脚本解析 `justfile` 自身，强制 `qa` 必须依赖检查脚本组、且检查组必须保持 glob 形态——**给门禁自身上的门禁**。新增检查脚本时无需手工登记，机制上不可能「写了检查忘了接线」。

**从事故沉淀自动化**：新增 `scripts/check_*.py` 时，若源自一次真实事故（而非假设），在脚本 docstring 记录案例，让防护可追溯、可理解。

## 版本命名闸（只读）

- `scripts/check_no_version_names.py` 由 `qa-check-scripts` glob 接线；扫描范围、白名单与识别规则以脚本为 SSOT。
- 处理：改为语义名；协议版本只经 `PROTOCOL_VERSION` 与 `host.describe` 协商。

## 注释闸（uncomment，只读）

- `scripts/check_uncomment.py` 只跑 `uncomment --check --changed-lines`（基准由 `UNCOMMENT_BASE` / `origin/HEAD` / `main` 决定）；禁止在 `just qa` 里删除或 `lint --fix`，避免污染工作区。
- 策略与保留规则 SSOT：根目录 `.uncomment.toml`；跳过用 `XYLITOL_SKIP_UNCOMMENT=1`，CI 需 `fetch-depth: 0`。
