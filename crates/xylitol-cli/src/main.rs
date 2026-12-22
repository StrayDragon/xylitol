//! 唯一用户主入口：`xylitol` 默认进内嵌 `nsh` TUI，其余子命令先立骨架。
//!
//! 只有本 crate 与 `[[app]]`（`app/`）允许依赖 `nsh-*`。

mod tui;

use std::{path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};

/// 未接线的子命令统一用它退出：2 与 clap 的用法错误同码，脚本能把「还没做」与「跑失败」分开。
const NOT_WIRED: u8 = 2;

#[derive(Parser)]
#[command(
    name = "xylitol",
    version,
    about = "面向个人开发者的开箱即用 coding agent",
    long_about = "XYlitol 是单二进制的 coding agent harness。不带子命令时进入内嵌 nsh TUI；\
                  web / serve / print / acp / mcp 是待接线的子命令骨架。"
)]
struct Cli {
    /// 直接指定 `nsh build` 产出的 `bundle.js`，跳过自动查找。
    #[arg(long, global = true, value_name = "PATH")]
    bundle: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// 同一份 `[[app]]` 的静态站点：托管 `nsh package --target web` 的产物
    Web,
    /// Host 守护进程（UDS / WS）
    Serve,
    /// 无头一次性执行，供 CI 与脚本编排
    Print,
    /// ACP v1 stdio 入口
    Acp,
    /// 实时 MCP 能力矩阵
    Mcp,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None => tui::run(cli.bundle.as_deref()),
        Some(Command::Web) => not_wired(
            "web",
            "静态站点托管待 Host 接线；产物用 `cd app && nsh package --target web`",
        ),
        Some(Command::Serve) => not_wired("serve", "Host 守护进程与 CS 传输待接线"),
        Some(Command::Print) => not_wired("print", "无头执行待 Host 接线"),
        Some(Command::Acp) => not_wired("acp", "ACP v1 适配器待接线"),
        Some(Command::Mcp) => not_wired("mcp", "MCP 能力矩阵待接线"),
    }
}

fn not_wired(name: &str, hint: &str) -> ExitCode {
    eprintln!("xylitol {name}: 尚未接线（{hint}）");
    ExitCode::from(NOT_WIRED)
}
