//! 唯一用户主入口：`xylitol` 默认进内嵌 `nsh` TUI，子命令覆盖 `serve` / `print` / `web` / `mcp` / `acp`。
//!
//! 只有本 crate 与 `app/` 允许依赖 `nsh-*`。

use std::{net::IpAddr, path::PathBuf, process::ExitCode};

use clap::{Parser, Subcommand};
use xylitol_cli::mcp_cmd::CapabilitiesFormat;
use xylitol_cli::print::{OutputFormat, PrintOptions};
use xylitol_cli::serve::ServeOptions;
use xylitol_cli::share::{ShareAction, ShareOptions};
use xylitol_cli::tui::TuiOptions;
use xylitol_cli::web::WebOptions;

/// 未接线的 Tier 2 或待批子命令统一用它退出：2 与 clap 的用法错误同码，便于脚本区分「未接线」与「执行失败」。
const NOT_WIRED: u8 = 2;

#[derive(Parser)]
#[command(
    name = "xylitol",
    version,
    about = "面向个人开发者的开箱即用 coding agent",
    long_about = "XYlitol 是单二进制的 coding agent harness。不带子命令时进入内嵌 nsh TUI；\
                  提供 serve / print / web / share / mcp / acp 子命令。"
)]
struct Cli {
    /// 直接指定 `nsh build` 产出的 `bundle.js`，跳过自动查找。
    #[arg(long, global = true, value_name = "PATH")]
    bundle: Option<PathBuf>,

    /// 开发期 TSX 热重载服务器地址（如 `http://127.0.0.1:8790`）。
    #[arg(long, global = true, value_name = "URL")]
    dev_server: Option<String>,

    /// 数据目录（默认 `~/.xylitol`）。
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,

    /// YAML 配置单路径。
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    /// 覆盖默认模型标识。
    #[arg(long, global = true, value_name = "MODEL")]
    model: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// 同一份 `app/` 的静态站点：与 `/rpc`、`/ws` 同源托管 `nsh package --target web -o .nsh/out/web` 产物
    Web {
        /// 静态产物目录（默认查找 `app/.nsh/out/web`）
        #[arg(long, value_name = "DIR")]
        web_dir: Option<PathBuf>,
        /// 回环监听端口（0 表示自动分配）
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// 监听网卡地址（默认仅回环；非回环监听会在 stderr 提示风险）
        #[arg(long, default_value = "127.0.0.1")]
        bind: IpAddr,
    },
    /// Host 守护进程（UDS / 回环 HTTP+WS + 0600 锁文件）
    Serve {
        /// 自定义 UDS 套接字路径
        #[arg(long, value_name = "PATH")]
        socket: Option<PathBuf>,
        /// 回环 HTTP/WS 端口（0 表示自动分配）
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// 监听网卡地址（默认仅回环；非回环监听会在 stderr 提示风险）
        #[arg(long, default_value = "127.0.0.1")]
        bind: IpAddr,
        /// 可选同源挂载的 Web 静态产物目录
        #[arg(long, value_name = "DIR")]
        web_dir: Option<PathBuf>,
    },
    /// 无头一次性执行，供 CI 与脚本编排
    #[command(visible_alias = "exec")]
    Print {
        /// 输入提示词（省略时从 stdin 读取）
        prompt: Option<String>,
        /// 目标项目根目录（默认当前目录）
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
        /// 输出格式：`text` 或 `stream-json`（NDJSON）
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        output_format: OutputFormat,
        /// 在 `stream-json` 中一并输出 `[[EphemeralDelta]]` 瞬态帧
        #[arg(long)]
        include_deltas: bool,
        /// 有界等待已配置 MCP Server 就绪的毫秒上限
        #[arg(long, default_value_t = 0)]
        wait_mcp: u64,
    },
    /// 零中继协作邀请管理（create / list / revoke）
    Share {
        #[command(subcommand)]
        action: ShareAction,
    },
    /// ACP v1 stdio 入口（Tier 2）
    Acp,
    /// MCP 客户端实时能力矩阵与运维命令
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },
}

#[derive(Subcommand)]
enum McpCommand {
    /// 输出「代码即真源」实时 MCP 能力矩阵
    Capabilities {
        /// 输出格式：`markdown` 或 `json`
        #[arg(long, value_enum, default_value_t = CapabilitiesFormat::Markdown)]
        format: CapabilitiesFormat,
        /// 尝试附带当前活跃 Host 的实时 MCP Server 状态
        #[arg(long)]
        live: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        None => xylitol_cli::tui::run(TuiOptions {
            bundle: cli.bundle,
            dev_server: cli.dev_server,
            data_dir: cli.data_dir,
            config_path: cli.config,
            model: cli.model,
        }),
        Some(Command::Web {
            web_dir,
            port,
            bind,
        }) => xylitol_cli::web::run(WebOptions {
            web_dir,
            data_dir: cli.data_dir,
            port,
            bind,
            config_path: cli.config,
            model: cli.model,
        }),
        Some(Command::Serve {
            socket,
            port,
            bind,
            web_dir,
        }) => xylitol_cli::serve::run(ServeOptions {
            data_dir: cli.data_dir,
            socket_path: socket,
            port,
            bind,
            config_path: cli.config,
            model: cli.model,
            web_dir,
        }),
        Some(Command::Print {
            prompt,
            project,
            output_format,
            include_deltas,
            wait_mcp,
        }) => {
            let project = project
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            xylitol_cli::print::run(PrintOptions {
                prompt,
                project,
                data_dir: cli.data_dir,
                config_path: cli.config,
                model: cli.model,
                output_format,
                include_deltas,
                wait_mcp_ms: wait_mcp,
            })
        }
        Some(Command::Share { action }) => xylitol_cli::share::run(ShareOptions {
            data_dir: cli.data_dir,
            action,
        }),
        Some(Command::Acp) => not_wired("acp", "ACP v1 适配器属 Tier 2 独立增量"),
        Some(Command::Mcp {
            action: McpCommand::Capabilities { format, live },
        }) => xylitol_cli::mcp_cmd::run_capabilities(format, live, cli.data_dir),
    }
}

fn not_wired(name: &str, hint: &str) -> ExitCode {
    eprintln!("xylitol {name}: 尚未接线（{hint}）");
    ExitCode::from(NOT_WIRED)
}
