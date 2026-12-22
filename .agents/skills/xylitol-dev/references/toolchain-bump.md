---
brief: "工具链与依赖 bump（rustup / stable pin / MSRV rust-version / cargo update / worktree CARGO_TARGET_DIR）"
---

# 工具链与依赖 bump

编译器钉 **stable 精确版本**（不追滚动 channel，也不用 nightly）。构建 / 磁盘调优按当次 rust 版本即时调研，勿套历史结论。

## SSOT

| 文件 | 钉什么 |
|---|---|
| `rust-toolchain.toml` | **实际编译器**：`channel = "x.y.z"` + `rustfmt`/`clippy` |
| 各 `Cargo.toml` 的 `rust-version` | Cargo MSRV **声明**，必须 `<=` pin 的编译器版本 |
| `Cargo.lock` | 解析出的 crate 图 |

不另写 bump 日志：新踩坑若六个月后仍真，收进本节硬规则；一次性现象写进 commit message。

## 工作流

1. **读本机与 pin**：`rustup check`；项目目录 `rustc --version --verbose`。确认 `which cargo` 指向 rustup proxy（`~/.cargo/bin` 在其它安装之前），否则 `rust-toolchain.toml` 不生效，本地门禁与 CI 编译器不一致。
2. **改 `channel`** 为精确 `x.y.z`，安装完整 sysroot：`rustup toolchain install x.y.z --profile minimal --component rustfmt,clippy`。中断安装会留下能 `--version` 却找不到 `core` 的残缺 rustc，须 uninstall、删目录、重装。
3. **对齐 `rust-version`**：写成 `<=` pin 的值。
4. **编译器门禁**：`cargo fmt --all`；`cargo clippy --workspace --all-features --all-targets -- -D warnings`。新 deny 就地改代码，不留兼容写法。
5. **依赖**：先改 `Cargo.toml` 再 `cargo update`（或 `-p <crate> --precise`），然后核对 lock 里的版本。**大版本**另开一轮，不和编译器 pin 捆在一起。
6. **验证**：`just qa` 绿再合并。

## 硬规则

- 不钉滚动 `channel`。
- 不为旧 rustc / 旧 crate 留兼容别名。
- 不在 skill / 仓库文档里写代理或镜像。
- `.cargo/config.toml` 只放稳定可用的设置；nightly-only flag（如 `-Zshare-generics`）不进该文件。
- 同 crate 多 worktree **禁止**共用 `CARGO_TARGET_DIR`（见根 `AGENTS.md`「Worktree 并行开发」）。

## 报告给用户

新 `channel`、`rustc --version` 一行、`rust-version`、lock 是否已 update、跳过的 major、`just qa` 是否绿。
