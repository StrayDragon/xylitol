---
brief: "测试分层与 lab_ 试验命名（单测 / 集成 / 快照 / wire 契约 / 禁 thread::sleep 与环境污染）"
---

# 测试分层与 `lab_` 约定

## 分层（按能否以有限注意力钉住行为）

| 层 | 载体 | 职责边界 |
|---|---|---|
| 单测 | `src` 内联 | 纯数据与组件边界；不重复全链路 |
| 集成测 | `crates/*/tests/` | 跨 crate 编排；一条测试跑完一条可观察路径 |
| 快照 | `insta` | 序列化形状与整屏布局回归 |
| wire 契约 | `wiremock` / 脚本化 mock | 假网关；含 must-not-send 断言 |
| 真环境 lab | `lab_` 前缀，人跑；不进 `just qa` | 只有真环境才有的行为 |

原则：**先问「哪一层能以有限注意力钉住这个行为」**，不为覆盖率堆量。同一行为不在两层重复断言。

## 试验 / 真环境验证命名（`lab_`）

试验性证据与真实网关探针 **统一前缀 `lab_`**：

| 形态 | 约定 | 是否进 `just qa` |
|---|---|---|
| `crates/*/examples/lab_*.rs` | 人跑维护 lab（`cargo run -p <pkg> --example lab_<name>`） | **否** |
| `crates/*/tests/lab_*.rs` | 可连接真实网关的 lab 二进制 | **否** |
| `#[test] fn lab_*`（无 `#[ignore]`） | 门禁内契约实验（无网或假网） | **是** |

新试验 **MUST** 用 `lab_`；禁止再引入 `evidence_` / `experiment_` 前缀。

## 并行与进程级全局状态纪律

- 新测试**禁止**无必要引入新的进程级可变全局；能注入则注入。
- 必须串行时用 `#[serial(<domain>_global)]`，**禁止**默认空组把无关域捆在一起。
- 主门禁走 nextest（一测一进程）：勿假设 in-process `#[serial]` 跨测生效。无固定端口 / 共享非 temp 路径等外部共享资源时**不**配置 `[test-groups]`；出现再开。
- 配置与存储测走注入与 tempfile；勿指向开发者真实状态目录。

## 时序

同步用 `Instant` 注入；async 用 `#[tokio::test(start_paused = true)]`。`thread::sleep` 做时序测试由 `scripts/check_test_discipline.py` 卡。

## 门禁脚本

`scripts/check_test_discipline.py` 卡三条：测试中 `set_var` 工作区环境键、硬编码 `/tmp` 路径、`thread::sleep`。`lab_*` 文件豁免。
