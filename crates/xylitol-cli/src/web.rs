//! `xylitol web`：在同一回环源同时托管 `app/` Web 静态产物与 `/api/bootstrap`、`/rpc`、`/ws`。

use crate::client::{build_host_config, default_lock_path, default_socket_path, resolve_data_dir};
use crate::serve::{RunningHostStack, warn_non_loopback};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tokio_util::sync::CancellationToken;

/// `xylitol web` 启动参数。
#[derive(Debug, Clone)]
pub struct WebOptions {
    pub web_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub port: u16,
    pub bind: IpAddr,
    pub config_path: Option<PathBuf>,
    pub model: Option<String>,
}

const WEB_BUILD_HINT: &str = "先打包 Web 静态产物：\n  \
    cd app && nsh package --target web -o .nsh/out/web";

/// 查找 `nsh package --target web -o .nsh/out/web` 的静态产物目录。
pub fn locate_web_dir(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = explicit {
        return validate_web_dir(dir);
    }
    if let Some(dir) = std::env::var_os("XYLITOL_WEB_DIR") {
        return validate_web_dir(Path::new(&dir));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("web"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            candidates.push(ancestor.join("app/.nsh/out/web/xylitol"));
            candidates.push(ancestor.join("app/.nsh/out/web"));
        }
    }
    for ancestor in Path::new(env!("CARGO_MANIFEST_DIR")).ancestors() {
        candidates.push(ancestor.join("app/.nsh/out/web/xylitol"));
        candidates.push(ancestor.join("app/.nsh/out/web"));
    }
    candidates
        .into_iter()
        .find(|d| d.join("index.html").is_file())
        .ok_or_else(|| format!("找不到 Web 静态产物目录（缺 index.html）\n{WEB_BUILD_HINT}"))
}

fn validate_web_dir(dir: &Path) -> Result<PathBuf, String> {
    if dir.join("index.html").is_file() {
        Ok(dir.to_path_buf())
    } else {
        Err(format!(
            "{} 不是有效的 Web 静态目录（缺 index.html）\n{WEB_BUILD_HINT}",
            dir.display()
        ))
    }
}

/// CLI `xylitol web` 同步入口。
pub fn run(opts: WebOptions) -> ExitCode {
    let web_dir = match locate_web_dir(opts.web_dir.as_deref()) {
        Ok(dir) => dir,
        Err(msg) => {
            eprintln!("xylitol web: {msg}");
            return ExitCode::FAILURE;
        }
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("xylitol web: 创建运行时失败: {e}");
            return ExitCode::FAILURE;
        }
    };

    rt.block_on(async move {
        let cancel = CancellationToken::new();
        let sig_cancel = cancel.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            sig_cancel.cancel();
        });

        let data_dir = resolve_data_dir(opts.data_dir.as_deref());
        let socket_path = default_socket_path(&data_dir);
        let lock_path = default_lock_path(&data_dir);
        let host_cfg = match build_host_config(
            &data_dir,
            opts.config_path.as_deref(),
            opts.model.as_deref(),
        ) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("xylitol web: {e}");
                return ExitCode::FAILURE;
            }
        };

        warn_non_loopback(opts.bind);
        let stack = match RunningHostStack::start_with_bind(
            host_cfg,
            socket_path,
            lock_path,
            opts.port,
            Some(web_dir),
            opts.bind,
        )
        .await
        {
            Ok(s) => s,
            Err(e) => {
                eprintln!("xylitol web: {e}");
                return ExitCode::FAILURE;
            }
        };

        eprintln!(
            "xylitol web 就绪: http://{} （按 Ctrl+C 退出）",
            stack.lock_info.http_addr
        );
        cancel.cancelled().await;
        match stack.shutdown().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("xylitol web: {e}");
                ExitCode::FAILURE
            }
        }
    })
}
