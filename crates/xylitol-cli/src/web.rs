//! `xylitol web`：在同一回环源同时托管 `app/` Web 静态产物与 `/api/bootstrap`、`/rpc`、`/ws`。

use crate::client::{build_host_config, default_lock_path, default_socket_path, resolve_data_dir};
use crate::serve::{RunningHostStack, warn_non_loopback};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tokio_util::sync::CancellationToken;

#[cfg(xylitol_embed_app)]
#[allow(dead_code)]
mod embedded_app {
    include!(concat!(env!("OUT_DIR"), "/embedded_app.rs"));
}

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
    let data_dir = resolve_data_dir(opts.data_dir.as_deref());
    let web_dir = match resolve_web_dir_for_run(opts.web_dir.as_deref(), &data_dir) {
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

/// 发布运行期的 Web 目录解析顺序：显式参数 → `XYLITOL_WEB_DIR` → 内嵌解压 → 磁盘查找。
pub fn resolve_web_dir_for_run(
    explicit: Option<&Path>,
    data_dir: &Path,
) -> Result<PathBuf, String> {
    if explicit.is_some() || std::env::var_os("XYLITOL_WEB_DIR").is_some() {
        return locate_web_dir(explicit);
    }
    #[cfg(xylitol_embed_app)]
    {
        return materialize_embedded_web_dir(
            &data_dir.join("assets"),
            embedded_app::EMBEDDED_WEB_FILES,
        );
    }
    #[cfg(not(xylitol_embed_app))]
    {
        let _ = data_dir;
        locate_web_dir(None)
    }
}

/// 将内嵌 Web 文件集按合并 BLAKE3 内容哈希原子解压到 `<assets_dir>/web-<hash16>/`。
pub fn materialize_embedded_web_dir(
    assets_dir: &Path,
    files: &[(&str, &[u8])],
) -> Result<PathBuf, String> {
    for (rel, _) in files {
        validate_rel_path(rel)?;
    }
    let mut sorted: Vec<(&str, &[u8])> = files.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = blake3::Hasher::new();
    for (rel, bytes) in &sorted {
        hasher.update(rel.as_bytes());
        hasher.update(&[0]);
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    let hash = hasher.finalize().to_hex();
    let short = &hash[..16];
    let target = assets_dir.join(format!("web-{short}"));
    let marker = target.join(".xylitol-embed-ok");

    std::fs::create_dir_all(assets_dir).map_err(|e| format!("创建资源目录失败: {e}"))?;
    if marker.is_file() {
        return Ok(target);
    }

    let tmp = assets_dir.join(format!(".web-{short}.{}.tmp", std::process::id()));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    std::fs::create_dir_all(&tmp).map_err(|e| format!("创建临时解压目录失败: {e}"))?;
    let write_result = (|| -> Result<(), String> {
        for (rel, bytes) in &sorted {
            let dst = tmp.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
            }
            std::fs::write(&dst, bytes).map_err(|e| format!("写入 {} 失败: {e}", dst.display()))?;
        }
        std::fs::write(tmp.join(".xylitol-embed-ok"), b"ok")
            .map_err(|e| format!("写入完成标记失败: {e}"))?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(err);
    }

    if marker.is_file() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(target);
    }
    if target.exists() {
        let _ = std::fs::remove_dir_all(&target);
    }
    if let Err(err) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_dir_all(&tmp);
        if marker.is_file() {
            return Ok(target);
        }
        return Err(format!("替换 Web 资源目录失败: {err}"));
    }
    Ok(target)
}

/// 拒绝绝对路径与含 `..` 组件的相对路径，防止内嵌清单越界写盘。
fn validate_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty() {
        return Err("内嵌 Web 文件相对路径为空".into());
    }
    let path = Path::new(rel);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(format!("非法内嵌 Web 文件路径: {rel}"));
    }
    Ok(())
}
