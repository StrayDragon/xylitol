# Design

## 选型：流程图而非状态机

`domain-security` `@req:r73` 是固定优先级的一次性裁决：显式 CLI 覆盖 → 无 trust 输入 → 持久 store → 默认策略 → UI 提示 → 回退 deny。
裁决一旦返回即结束，没有「回到起点」的稳态，故取 `@flow`（E1–E3，不走 E4），不取 `@transitions`。

## 落表依据

| 节点 | 来源 |
| --- | --- |
| 解析入口 | 正文「项目 trust 解析 须遵循固定优先级」 |
| 显式 CLI 覆盖 | 正文 (1) 与 `resolve.rs:36` 的 `trust_override` 分支 |
| 无 trust 输入 | 正文 (2) 与 `resolve.rs:49` 的 `has_trust_inputs` 分支 |
| 持久 store 命中 | 正文 (3) 与 `resolve.rs:57` 的 `is_project_trusted` 分支 |
| 有 UI 提示 | 正文 (5) 的 `has_ui` 条件，`resolve.rs:64` 的 `!has_ui` 回退 |
| 回退 deny | 正文 (6) 与 `resolve.rs:83` 的取消分支 |

## 守卫措辞

守卫列只用正文原词（显式 CLI 覆盖 / 无 trust 所需输入 / 持久 store 命中 / has_ui 为 true / 用户确认 / 回退），不新增条件。
正文第 (4) 项「配置默认策略（always / never / ask）」在代码中只有 `DefaultProjectTrust::Ask` 一个取值且参数未被消费（`resolve.rs:28` 的 `_default_policy`）；
表里不画 always / never 分支，避免编造转移。该差异记入 `## Further Notes`，不改正文语义。

## BDD 影响

新场景大纲沿用正文既有措辞，不引入未绑定 `#[scenario]` 的新场景名；现有画图大纲（如 `infra-mcp` 工具表冻结）同样不在 `bindings_infra_mcp_extra.rs` 中绑定，
本 change 不为此新增测试框架。
