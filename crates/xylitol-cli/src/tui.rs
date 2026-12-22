//! 把 `[[app]]` 的 `bundle.js` 挂进本进程的终端。
//!
//! 终端会话（raw mode、交替屏、kitty 键盘协议、能力探测、帧同步输出、信号与 panic 还原）
//! 全部交给 `nsh-tui-host`：它是 `nsh` 官方的内嵌宿主，其 `Args` 把「embedding program」
//! 列为使用者。本模块只负责找到 bundle 并把 `AppOptions` 交过去，不手写第二份终端循环。

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
};

use nsh_platform_tui::AppOptions;
use nsh_tui_host::Args;

/// 找不到产物时给出的自助提示：开发期与打包期各一条正路。
const BUILD_HINT: &str = "先构建前端产物：\n  \
     cd app && nsh build                 # 开发：app/.nsh/out/bundle.js\n  \
     cd app && nsh run --target tui      # 开发：带 TSX 热重载\n  \
     cd app && nsh package --target tui  # 打包：可执行文件旁的 nsh/ 目录";

pub fn run(explicit: Option<&Path>) -> ExitCode {
    let bundle = match locate(explicit) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("xylitol: {message}\n{BUILD_HINT}");
            return ExitCode::FAILURE;
        }
    };
    // ~keep `Args` 是 `#[non_exhaustive]`：外部只能取默认值再改字段，不能用结构体字面量。
    let mut args = Args::default();
    args.bundle = Some(bundle);
    match nsh_tui_host::main_with_args(AppOptions::default(), args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xylitol: {error}");
            ExitCode::FAILURE
        }
    }
}

/// bundle 的查找顺序：显式参数 → `XYLITOL_APP_BUNDLE` → 可执行文件旁（打包布局）
/// → 当前目录向上（在仓库里跑）→ 编译期 manifest 目录向上（`cargo run` 的典型布局）。
fn locate(explicit: Option<&Path>) -> Result<PathBuf, String> {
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
