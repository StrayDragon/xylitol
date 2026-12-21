use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use sha2::{Digest, Sha256};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let guest_dir = manifest_dir.join("guest");
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let target_dir = workspace_root.join("target").join("codemode-guest");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let out_wasm = out_dir.join("guest.wasm");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=guest/Cargo.toml");
    println!("cargo:rerun-if-changed=guest/Cargo.lock");
    println!("cargo:rerun-if-changed=guest/src");

    if out_wasm.exists() && !needs_rebuild(&out_wasm, &guest_dir, &manifest_dir.join("build.rs")) {
        log_sha256(&out_wasm);
        return;
    }

    let sdk = resolve_sdk();
    let clang = sdk.join("bin").join("clang");
    let ar = sdk.join("bin").join("llvm-ar");
    let sysroot = sdk.join("share").join("wasi-sysroot");

    let status = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "build",
            "--release",
            "--target",
            "wasm32-wasip1",
            "--target-dir",
            target_dir.to_str().expect("target dir"),
            "--manifest-path",
            guest_dir.join("Cargo.toml").to_str().expect("manifest"),
        ])
        .env("CC_wasm32_wasip1", &clang)
        .env("AR_wasm32_wasip1", &ar)
        .env(
            "CFLAGS_wasm32_wasip1",
            format!("--sysroot={}", sysroot.display()),
        )
        .env("WASI_SDK", &sdk)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status()
        .unwrap_or_else(|error| panic!("failed to spawn cargo for codemode guest: {error}"));
    if !status.success() {
        panic!(
            "codemode guest build failed. Check WASI_SDK_PATH (WASI SDK 24) and run: just codemode-guest"
        );
    }

    let built = target_dir
        .join("wasm32-wasip1")
        .join("release")
        .join("xylitol_codemode_guest.wasm");
    fs::copy(&built, &out_wasm).unwrap_or_else(|error| {
        panic!(
            "failed to copy {} to {}: {error}",
            built.display(),
            out_wasm.display()
        )
    });
    log_sha256(&out_wasm);
}

/// ~keep WASI SDK 24 解析：先 WASI_SDK_PATH，再 `just wasi-sdk` 默认位置；环境变量易丢，回退让裸 cargo build 可用。
fn resolve_sdk() -> PathBuf {
    let valid = |path: &Path| {
        path.join("bin/clang").exists()
            && path.join("bin/llvm-ar").exists()
            && path.join("share/wasi-sysroot").exists()
    };

    let from_env = env::var("WASI_SDK_PATH").ok().filter(|s| !s.is_empty());
    if let Some(raw) = &from_env {
        let path = PathBuf::from(raw);
        if !valid(&path) {
            panic!("{}", sdk_bootstrap_help(Some(&path)));
        }
        println!(
            "cargo:warning=codemode guest: WASI SDK from WASI_SDK_PATH={}",
            path.display()
        );
        return path;
    }

    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
    if let Some(home) = home {
        let fallback = PathBuf::from(home).join(".local/share/wasi-sdk-24");
        if valid(&fallback) {
            println!(
                "cargo:warning=codemode guest: WASI SDK from default install {} (set WASI_SDK_PATH to override)",
                fallback.display()
            );
            return fallback;
        }
    }

    panic!("{}", sdk_bootstrap_help(None));
}

fn sdk_bootstrap_help(sdk_path: Option<&Path>) -> String {
    let mut help = match sdk_path {
        Some(path) => format!(
            "WASI_SDK_PATH={} does not look like WASI SDK 24 (need bin/clang, bin/llvm-ar, share/wasi-sysroot).\n",
            path.display()
        ),
        None => "WASI_SDK_PATH is not set and ~/.local/share/wasi-sdk-24 is missing.\n".to_string(),
    };
    help.push_str(concat!(
        "codemode guest compiles guest.wasm from source for wasm32-wasip1.\n",
        "One-shot bootstrap:\n",
        "    just wasi-sdk\n",
        "  (downloads WASI SDK 24 to ~/.local/share/wasi-sdk-24; the build script\n",
        "   picks it up automatically, no export needed)\n",
        "Manual bootstrap:\n",
        "    1. download wasi-sdk-24.0-<arch>-linux.tar.gz (or -macos.tar.gz) from\n",
        "       https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-24\n",
        "    2. tar -xzf <tarball> -C ~/.local/share/wasi-sdk-24 --strip-components=1\n",
        "    3. rustup target add wasm32-wasip1\n",
        "Then re-run cargo build; this build script compiles the guest itself.",
    ));
    help
}

fn needs_rebuild(wasm: &Path, guest_dir: &Path, build_rs: &Path) -> bool {
    let Some(wasm_time) = modified(wasm) else {
        return true;
    };
    let mut newest = modified(build_rs);
    for path in [
        guest_dir.join("Cargo.toml"),
        guest_dir.join("Cargo.lock"),
        guest_dir.join("src"),
    ] {
        newest = newest.max(modified_tree(&path));
    }
    newest.is_some_and(|newest| newest > wasm_time)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn modified_tree(path: &Path) -> Option<SystemTime> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.is_file() {
        return metadata.modified().ok();
    }
    let mut newest = metadata.modified().ok();
    for entry in fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        newest = newest.max(modified_tree(&entry.path()));
    }
    newest
}

fn log_sha256(path: &Path) {
    let bytes = fs::read(path).expect("read guest wasm");
    let digest = Sha256::digest(&bytes);
    let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    println!("cargo:warning=codemode guest wasm sha256={hash}");
}
