//! 构建期可选内嵌 `app/` 产物：仅在 `XYLITOL_EMBED_APP=1` 时校验并生成嵌入表。
//!
//! 采用环境变量而非 Cargo feature，避免 `just qa --all-features` 在无 `nsh` 产物的环境误触发。

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(xylitol_embed_app)");
    println!("cargo:rerun-if-env-changed=XYLITOL_EMBED_APP");
    if std::env::var("XYLITOL_EMBED_APP").as_deref() != Ok("1") {
        return;
    }

    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root is two levels above xylitol-cli");
    let app_out = repo_root.join("app/.nsh/out");
    let bundle = app_out.join("bundle.js");
    let web_root = app_out.join("web");
    let web_dir = if web_root.join("xylitol/index.html").is_file() {
        web_root.join("xylitol")
    } else if web_root.join("index.html").is_file() {
        web_root.clone()
    } else {
        panic!(
            "missing embedded app assets: expected {} or {}; run 'just release-build' or build app/ first",
            web_root.join("xylitol/index.html").display(),
            web_root.join("index.html").display()
        );
    };
    if !bundle.is_file() {
        panic!(
            "missing embedded app bundle: {}; run 'just release-build' or build app/ first",
            bundle.display()
        );
    }
    let capabilities = app_out.join("capabilities.json");
    let app_json = app_out.join("app.json");
    if !capabilities.is_file() {
        panic!(
            "missing embedded app capabilities: {}; run 'just release-build' or build app/ first",
            capabilities.display()
        );
    }
    if !app_json.is_file() {
        panic!(
            "missing embedded app manifest: {}; run 'just release-build' or build app/ first",
            app_json.display()
        );
    }

    println!("cargo:rerun-if-changed={}", bundle.display());
    println!("cargo:rerun-if-changed={}", capabilities.display());
    println!("cargo:rerun-if-changed={}", app_json.display());
    let mut rel_paths = Vec::new();
    collect_files(&web_dir, &web_dir, &mut rel_paths);
    rel_paths.sort();
    for rel in &rel_paths {
        println!("cargo:rerun-if-changed={}", web_dir.join(rel).display());
    }

    println!("cargo:rustc-cfg=xylitol_embed_app");

    let mut generated = String::new();
    generated.push_str("// 由 build.rs 生成；仅在 cfg(xylitol_embed_app) 时编译。\n");
    writeln!(
        generated,
        "pub const EMBEDDED_TUI_BUNDLE: &[u8] = include_bytes!({:?});",
        bundle.to_string_lossy()
    )
    .expect("write bundle const");
    writeln!(
        generated,
        "pub const EMBEDDED_TUI_CAPABILITIES: &[u8] = include_bytes!({:?});",
        capabilities.to_string_lossy()
    )
    .expect("write capabilities const");
    writeln!(
        generated,
        "pub const EMBEDDED_TUI_APP_JSON: &[u8] = include_bytes!({:?});",
        app_json.to_string_lossy()
    )
    .expect("write app manifest const");
    generated.push_str("pub const EMBEDDED_WEB_FILES: &[(&str, &[u8])] = &[\n");
    for rel in &rel_paths {
        let abs = web_dir.join(rel);
        writeln!(
            generated,
            "    ({rel:?}, include_bytes!({:?})),",
            abs.to_string_lossy()
        )
        .expect("write web entry");
    }
    generated.push_str("];\n");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("embedded_app.rs"), generated).expect("write embedded_app.rs");
}

/// 递归收集相对路径（统一 `/` 分隔），按确定性顺序返回。
fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("read dir {} failed: {err}", dir.display()))
        .map(|entry| entry.expect("read dir entry"))
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .expect("file under web root")
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
}
