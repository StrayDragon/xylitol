<!-- LLMANSPEC:START -->

<!-- 由 `llman-sdd init [--update]` 自动维护 -->

# 项目定理（`llmanspec/theorems/`）

本目录存放**人类独占维护的项目定理（最高优先级只读硬不变量）**，单文件单定理（`*.yaml`/`*.yml`），通常受跨平台 OS 强锁保护。

## Agent 红线纪律

1. **绝对只读**：严禁修改、删除、解锁或绕过本目录任何 `.yaml` 文件，严禁通过削弱测试或挪出 `scope` 规避语义约束。
2. **写前全量索引**：规划、立项与改码前运行 `llman-sdd theorem list` 扫描全量索引；命中作用域或语义时运行 `llman-sdd theorem show <id>` 或直读 `.yaml`。
3. **冲突立即停机**：规划、规格或实现与 `severity: hard` 定理冲突时，**立即停工**并报告定理 `id`、原文、冲突点与可选方案，等待人类裁决。
4. **写命令仅人类 TTY 可用**：`theorem add` / `edit` / `remove` / `lock` / `unlock` / `migrate` 受 TTY 门禁保护，由人类直接执行。

## 常用只读命令

- 查阅索引或全文：`llman-sdd theorem list`、`llman-sdd theorem list --full`、`llman-sdd theorem show <id>`
- 门禁校验与诊断：`llman-sdd theorem check --deny-changes --run-verify`、`llman-sdd theorem check --require-locked`、`llman-sdd theorem status`、`llman-sdd theorem doctor`
<!-- LLMANSPEC:END -->
