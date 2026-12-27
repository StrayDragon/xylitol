//! 把 `app/` 的 `bundle.js`（或开发期 `--dev-server`）挂进本进程的终端，并通过 `AppOptions.host` 直通本机 `xylitol-host`。
//!
//! 终端会话（raw mode、交替屏、kitty 键盘协议、能力探测、帧同步输出、信号与 panic 还原）
//! 全部交给 `nsh-tui-host`，本模块不手写第二份终端循环，也不自行注册 SIGINT/SIGTERM/SIGHUP。

#[cfg(unix)]
use crate::bridge::configure_host_channel_with_lock;
use crate::client::{
    build_host_config, default_lock_path, default_socket_path, probe_existing_host,
    resolve_data_dir,
};
use crate::serve::RunningHostStack;
use clap::Parser;
use nsh_platform_tui::{AppOptions, HostChannel};
use nsh_tui_host::Args;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[cfg(xylitol_embed_app)]
#[allow(dead_code)]
mod embedded_app {
    include!(concat!(env!("OUT_DIR"), "/embedded_app.rs"));
}

/// 找不到产物时给出的自助提示：开发期热重载与构建产物各一条正路。
const BUILD_HINT: &str = "先构建前端产物或启动热重载服务器：\n  \
     cd app && nsh build                 # 生成 app/.nsh/out/bundle.js\n  \
     cd app && nsh run --target tui      # 开发期 TSX 热重载（配合 xylitol --dev-server）";

/// 内嵌 TUI 启动选项。
#[derive(Debug, Clone, Default)]
pub struct TuiOptions {
    pub bundle: Option<PathBuf>,
    pub dev_server: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub model: Option<String>,
}

pub fn run(opts: TuiOptions) -> ExitCode {
    // ~keep 统一使用 Args::try_parse_from(["xylitol"]) 规避与外层 clap 抢占 std::env::args() 及 Args #[non_exhaustive] 约束。
    let mut args = match Args::try_parse_from(["xylitol"]) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("xylitol: 初始化 nsh-tui-host 参数失败: {e}");
            return ExitCode::FAILURE;
        }
    };

    let data_dir = resolve_data_dir(opts.data_dir.as_deref());
    if let Some(dev_url) = opts.dev_server {
        args.dev_server = Some(dev_url);
    } else {
        match resolve_bundle_for_run(opts.bundle.as_deref(), &data_dir) {
            Ok(path) => args.bundle = Some(path),
            Err(message) => {
                eprintln!("xylitol: {message}\n{BUILD_HINT}");
                return ExitCode::FAILURE;
            }
        }
    }

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("xylitol: 创建异步运行时失败: {e}");
            return ExitCode::FAILURE;
        }
    };

    let project_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    #[cfg(unix)]
    let (uds_path, lock_path, owned_stack): (PathBuf, PathBuf, Option<RunningHostStack>) = rt
        .block_on(async {
            let lock = default_lock_path(&data_dir);
            if let Some(existing) = probe_existing_host(&data_dir).await {
                return Ok((existing.uds_path, lock, None));
            }
            let host_cfg = build_host_config(
                &data_dir,
                opts.config_path.as_deref(),
                opts.model.as_deref(),
            )?;
            let sock = default_socket_path(&data_dir);
            let stack =
                RunningHostStack::start(host_cfg, sock.clone(), lock.clone(), 0, None).await?;
            Ok::<_, String>((sock, lock, Some(stack)))
        })
        .unwrap_or_else(|err| {
            eprintln!("xylitol: 启动本机 Host 失败: {err}");
            std::process::exit(1);
        });

    let mut options = AppOptions::default();
    #[cfg(unix)]
    {
        let channel = HostChannel::new();
        configure_host_channel_with_lock(
            &channel,
            uds_path,
            Some(lock_path),
            &project_root,
            rt.handle().clone(),
        );
        options.host = channel;
    }

    let result = nsh_tui_host::main_with_args(options, args);

    #[cfg(unix)]
    if let Some(stack) = owned_stack {
        let _ = rt.block_on(stack.shutdown());
    }

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xylitol: {error}");
            ExitCode::FAILURE
        }
    }
}

/// 发布运行期的 bundle 解析顺序：显式参数 → `XYLITOL_APP_BUNDLE` → 内嵌材质化 → 磁盘查找。
pub fn resolve_bundle_for_run(explicit: Option<&Path>, data_dir: &Path) -> Result<PathBuf, String> {
    if explicit.is_some() || std::env::var_os("XYLITOL_APP_BUNDLE").is_some() {
        return locate_bundle(explicit);
    }
    #[cfg(xylitol_embed_app)]
    {
        return materialize_embedded_app(
            &data_dir.join("assets"),
            embedded_app::EMBEDDED_TUI_BUNDLE,
            embedded_app::EMBEDDED_TUI_CAPABILITIES,
            embedded_app::EMBEDDED_TUI_APP_JSON,
        );
    }
    #[cfg(not(xylitol_embed_app))]
    {
        let _ = data_dir;
        locate_bundle(None)
    }
}

/// 将内嵌 TUI 资产（bundle 与 nsh 读取的同级能力/清单文件）按内容哈希原子落盘到缓存目录。
pub fn materialize_embedded_app(
    cache_dir: &Path,
    bundle: &[u8],
    capabilities: &[u8],
    app_json: &[u8],
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(cache_dir).map_err(|e| format!("创建缓存目录失败: {e}"))?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(bundle);
    hasher.update(capabilities);
    hasher.update(app_json);
    let hash = hasher.finalize().to_hex();
    let dir = cache_dir.join(format!("app-{}", &hash[..16]));
    let target = dir.join("bundle.js");
    if target.is_file() {
        return Ok(target);
    }
    let tmp = cache_dir.join(format!(".app-{}.{}.tmp", &hash[..16], std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let written = (|| -> Result<(), String> {
        std::fs::create_dir_all(&tmp).map_err(|e| format!("创建应用缓存目录失败: {e}"))?;
        std::fs::write(tmp.join("bundle.js"), bundle)
            .map_err(|e| format!("写入 bundle 缓存失败: {e}"))?;
        std::fs::write(tmp.join("capabilities.json"), capabilities)
            .map_err(|e| format!("写入 capabilities 缓存失败: {e}"))?;
        std::fs::write(tmp.join("app.json"), app_json)
            .map_err(|e| format!("写入 app.json 缓存失败: {e}"))?;
        Ok(())
    })();
    if let Err(err) = written {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(err);
    }
    match std::fs::rename(&tmp, &dir) {
        Ok(()) => Ok(target),
        Err(err) => {
            let _ = std::fs::remove_dir_all(&tmp);
            if target.is_file() {
                Ok(target)
            } else {
                Err(format!("替换应用缓存失败: {err}"))
            }
        }
    }
}

/// `bundle.js` 的查找顺序：显式参数 → `XYLITOL_APP_BUNDLE` → 可执行文件旁
/// → 当前目录向上（在仓库里跑）→ 编译期 manifest 目录向上（`cargo run` 的典型布局）。
pub fn locate_bundle(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return existing(path);
    }
    if let Some(path) = std::env::var_os("XYLITOL_APP_BUNDLE") {
        return existing(Path::new(&path));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("bundle.js"));
        candidates.push(dir.join("nsh").join("bundle.js"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.extend(app_bundles(&cwd));
    }
    candidates.extend(app_bundles(Path::new(env!("CARGO_MANIFEST_DIR"))));
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| "找不到前端产物 bundle.js".to_owned())
}

fn app_bundles(from: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    from.ancestors()
        .map(|dir| dir.join("app/.nsh/out/bundle.js"))
}

fn existing(path: &Path) -> Result<PathBuf, String> {
    path.is_file()
        .then(|| path.to_path_buf())
        .ok_or_else(|| format!("{} 不是可读的 bundle.js", path.display()))
}
