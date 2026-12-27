//! Batch 2 端到端集成测试：`nsh/host` 6 动词权限与 `HostChannel` 装配、内嵌 `bundle.js` BLAKE3 缓存与 `xylitol web` 目录查找。

use nsh_platform_tui::HostChannel;
use std::fs;
use tempfile::TempDir;
use xylitol_cli::bridge::ALLOWED_HOST_METHODS;
use xylitol_cli::tui::materialize_embedded_app;
use xylitol_cli::web::locate_web_dir;

#[test]
fn nsh_json_host_capabilities_match_bridge_whitelist() {
    let manifest_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/nsh.json");
    let raw = fs::read_to_string(&manifest_path).expect("read app/nsh.json");
    let json: serde_json::Value = serde_json::from_str(&raw).expect("parse app/nsh.json");
    let granted: Vec<String> = json["capabilities"]["host"]
        .as_array()
        .expect("capabilities.host array")
        .iter()
        .map(|v| v.as_str().expect("string grant").to_owned())
        .collect();

    let expected: Vec<String> = ALLOWED_HOST_METHODS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(
        granted, expected,
        "app/nsh.json capabilities.host 必须与 bridge.rs 动词白名单精确一致"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn host_channel_sets_project_params_and_materializes_bundle_and_locates_web_dir() {
    let dir = TempDir::new().unwrap();
    let project = dir.path().join("my-proj");
    fs::create_dir_all(&project).unwrap();

    let channel = HostChannel::new();
    let sock = dir.path().join("host.sock");
    xylitol_cli::bridge::configure_host_channel(
        &channel,
        sock,
        &project,
        tokio::runtime::Handle::current(),
    );
    let params = channel.params();
    assert_eq!(
        params.get("projectRoot").and_then(|v| v.as_str()),
        Some(project.to_string_lossy().as_ref())
    );
    assert_eq!(params.get("target").and_then(|v| v.as_str()), Some("tui"));

    let cache = dir.path().join("cache");
    let capabilities = br#"{"host":["thread.attach"]}"#;
    let app_json = br#"{"id":"com.example.app"}"#;
    let p1 = materialize_embedded_app(&cache, b"console.log(1);", capabilities, app_json).unwrap();
    let p2 = materialize_embedded_app(&cache, b"console.log(1);", capabilities, app_json).unwrap();
    assert_eq!(p1, p2);
    assert_eq!(fs::read(&p1).unwrap(), b"console.log(1);");
    assert_eq!(
        fs::read(p1.parent().unwrap().join("capabilities.json")).unwrap(),
        capabilities
    );

    let web_dir = dir.path().join("web");
    fs::create_dir_all(&web_dir).unwrap();
    assert!(locate_web_dir(Some(&web_dir)).is_err());
    fs::write(web_dir.join("index.html"), "<html></html>").unwrap();
    assert_eq!(locate_web_dir(Some(&web_dir)).unwrap(), web_dir);
}
