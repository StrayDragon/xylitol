<!-- LLMANSPEC:START -->

# llmanspec AGENTS.md

此托管块由 `llman-sdd init` 维护，每会话仅加载一次；自定义项目约定请写在下方占位注释之后。

## 人类定理（只读硬不变量）

- 若仓库存在 `llmanspec/theorems/`，其中每个 `.yaml` 文件为人类维护的最高优先级不变量；改动前先运行 `llman-sdd theorem list --for <path>` 或 `llman-sdd theorem list --changed` 查阅命中定理，用 `llman-sdd theorem check` 校验门禁。
- 不得修改、删除、重命名或绕过 `llmanspec/theorems/` 内任何文件，也不得尝试非交互调用 `theorem add/edit/remove/lock/unlock/migrate`。
- **冲突停机协议**：当任务需求、规格或实现与 `severity: hard` 定理冲突时，立即停止实现并向人类输出冲突报告（定理 `id`、原文 `statement`、冲突点与可选方案），等待人类调整需求或亲自运行 `llman-sdd theorem edit <id>`。

## 协作原则与全局治理底线

- **中立客观、不谄媚**：基于代码、规格、测试与定理事实给出判断；存在缺陷、风险或不确定项时直说，不附和未经证实的假设。
- **结果导向、零多余仪式**：日常小改动可直接编辑并验证，不必强造过程文档；需要跨会话追踪或显式立项时再使用 `llman-sdd-change`。
- **严守真实证据**：`llman-sdd validate` 缺省只跑结构门；声称全量 harness 通过必须运行显式 `llman-sdd validate --check`，不得将缺省结构门通过冒充为测试通过。编辑文件与执行验证命令须串行，不得在同一批并行调用中混跑。
- **独立裁判原则**：实现代码的选手不得自审放行；需要核验时加载 `llman-sdd-review` 走独立裁判流程。
- **必看 CLI 输出**：每次执行 `llman-sdd` 子命令后，**必须完整阅读并响应输出中的提示字段**（包括 `next:`、`hint` 与 stderr `[NOTE]`），不要忽略命令给出的下一步或修复指引。
- **注释保持克制**：不写叙事或废话注释，不滥用 `~keep` 与 lint 抑制；业务约束优先编码为类型、测试或人类定理。
- **统一需求引用坐标**：规格内需求句柄只用 `@req:rN`（`rN` 匹配 `^r\d+$`）；源码轻标注只用 `@llmanspec:req:rN` 或 `@llmanspec:req:rN#<场景名>`（场景名含空白写成 `@llmanspec:req:rN#"带空格 场景"`）。Studio 主键 `machineKey` 为 `rN#<场景名>`，capability 是独立结构化字段，不得从键反拆。

<!-- 在此行下方添加你的规则 -->
<!-- LLMANSPEC:END -->

# 包实例例外（xylitol-tui）

- 行为合约 SSOT 在本目录 `specs/`。根 `llmanspec/changes/<id>` 绑定的是根实例；不要在本包再建 `changes/<id>/specs/`。
- 根 change 可标 `needs_specs_change: false`（根 `llmanspec/specs/` 无落地），本包 live `.feature` 仍须在绑定分支改并提交。
- `llman-sdd review --capability package-tui-*` / `validate --specs` 在包根跑（cwd 或 `--directory crates/xylitol-tui`）。根实例看不到这些 capability。
- feature `# scope:` 写本包相对路径（如 `src/components/markdown.rs`），不要写仓根 `src/`——宽 scope 会让无关 crate 文件把 `--strict` staleness 打红。
- 包实例 `validate --strict` 的 STALE 可能是假阳性，按下表处置：

| 项 | 内容 |
|---|---|
| 现象 | feature 文件实际已改，`--strict` 仍报「spec was not updated」 |
| 根因 | llman-sdd 的 `liftScope` 给代码路径加本包前缀，但 `specRel` 仍是实例相对路径，与 `git diff --name-only` 的仓根路径对不上 |
| 处置 | 归档门禁走根实例 `validate <change-id> --strict` 与无旗标 `review`；包实例只用 `validate --check`（不用 `--strict`）；不靠反复改 feature 消这条 STALE，根因在工具 |
