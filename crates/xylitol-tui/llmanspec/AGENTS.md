<!-- LLMANSPEC:START -->

# llmanspec AGENTS.md

此文件由根目录的 `AGENTS.md` 托管块引用。可在此添加项目特定的规则、
上下文或约定，以便 AI 代理遵守。

## 人类定理（只读硬不变量）

- 若仓库存在 `llmanspec/theorems/`，其中条目为人类维护的只读硬不变量（可运行 `llman-sdd theorem list` 查阅，用 `llman-sdd theorem check` 核验封签与关联门禁）。
- 每次会话开始前 必须 查阅并严格遵守这些不变量；Agent 不得 擅自修改、删除或绕过 `llmanspec/theorems/` 内任何文件。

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
