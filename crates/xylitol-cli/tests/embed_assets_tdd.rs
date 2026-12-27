//! 内嵌应用资产落盘单测：幂等、路径穿越拒绝与显式 CLI 参数优先级。

use std::fs;
use tempfile::TempDir;
use xylitol_cli::tui::{materialize_embedded_app, resolve_bundle_for_run};
use xylitol_cli::web::{locate_web_dir, materialize_embedded_web_dir, resolve_web_dir_for_run};

#[test]
fn embedded_bundle_is_content_addressed_and_idempotent() {
    let dir = TempDir::new().unwrap();
    let cache = dir.path().join("assets");
    let capabilities = br#"{"host":["thread.attach"]}"#;
    let app_json = br#"{"id":"com.example.app"}"#;

    let first =
        materialize_embedded_app(&cache, b"console.log('v1');", capabilities, app_json).unwrap();
    let second =
        materialize_embedded_app(&cache, b"console.log('v1');", capabilities, app_json).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.file_name().unwrap(), "bundle.js");
    let app_dir = first.parent().unwrap();
    assert!(
        app_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("app-")
    );
    assert_eq!(fs::read(&first).unwrap(), b"console.log('v1');");
    assert_eq!(
        fs::read(app_dir.join("capabilities.json")).unwrap(),
        capabilities
    );
    assert_eq!(fs::read(app_dir.join("app.json")).unwrap(), app_json);

    let other =
        materialize_embedded_app(&cache, b"console.log('v2');", capabilities, app_json).unwrap();
    assert_ne!(first, other);
    assert!(other.is_file());

    let other_caps = materialize_embedded_app(
        &cache,
        b"console.log('v1');",
        br#"{"host":["thread.submit"]}"#,
        app_json,
    )
    .unwrap();
    assert_ne!(first, other_caps);
}

#[test]
fn embedded_web_dir_extracts_idempotently_with_marker() {
    let dir = TempDir::new().unwrap();
    let assets = dir.path().join("assets");
    let files: &[(&str, &[u8])] = &[
        ("index.html", b"<!doctype html><title>probe</title>"),
        ("assets/app.js", b"console.log('app');"),
        ("assets/app.js.br", b"BROTLI-BYTES"),
    ];

    let first = materialize_embedded_web_dir(&assets, files).unwrap();
    let second = materialize_embedded_web_dir(&assets, files).unwrap();
    assert_eq!(first, second);
    let name = first.file_name().unwrap().to_string_lossy().to_string();
    assert!(name.starts_with("web-"));
    assert_eq!(name.len(), "web-".len() + 16);
    assert!(first.join(".xylitol-embed-ok").is_file());
    assert_eq!(
        fs::read(first.join("index.html")).unwrap(),
        b"<!doctype html><title>probe</title>"
    );
    assert_eq!(
        fs::read(first.join("assets/app.js")).unwrap(),
        b"console.log('app');"
    );
    assert_eq!(
        fs::read(first.join("assets/app.js.br")).unwrap(),
        b"BROTLI-BYTES"
    );
    assert_eq!(fs::read_dir(&assets).unwrap().count(), 1);
}

#[test]
fn embedded_web_dir_rejects_traversal_and_absolute_paths() {
    let dir = TempDir::new().unwrap();
    let assets = dir.path().join("assets");

    let traversal: &[(&str, &[u8])] = &[("../escape.txt", b"nope")];
    assert!(materialize_embedded_web_dir(&assets, traversal).is_err());
    assert!(!dir.path().join("escape.txt").exists());

    let nested_traversal: &[(&str, &[u8])] = &[("a/../../escape.txt", b"nope")];
    assert!(materialize_embedded_web_dir(&assets, nested_traversal).is_err());

    let absolute: &[(&str, &[u8])] = &[("/etc/passwd", b"nope")];
    assert!(materialize_embedded_web_dir(&assets, absolute).is_err());

    let empty: &[(&str, &[u8])] = &[("", b"nope")];
    assert!(materialize_embedded_web_dir(&assets, empty).is_err());
    assert!(!assets.exists() || fs::read_dir(&assets).unwrap().count() == 0);
}

#[test]
fn explicit_cli_flags_override_default_lookup() {
    let dir = TempDir::new().unwrap();
    let bundle = dir.path().join("custom-bundle.js");
    fs::write(&bundle, "console.log('explicit');").unwrap();
    let data_dir = dir.path().join("data");

    assert_eq!(
        resolve_bundle_for_run(Some(&bundle), &data_dir).unwrap(),
        bundle
    );

    let missing_bundle = dir.path().join("missing.js");
    assert!(resolve_bundle_for_run(Some(&missing_bundle), &data_dir).is_err());

    let web_dir = dir.path().join("web");
    fs::create_dir_all(&web_dir).unwrap();
    fs::write(web_dir.join("index.html"), "<!doctype html>").unwrap();
    assert_eq!(
        resolve_web_dir_for_run(Some(&web_dir), &data_dir).unwrap(),
        web_dir
    );
    assert_eq!(locate_web_dir(Some(&web_dir)).unwrap(), web_dir);

    let missing_web = dir.path().join("missing-web");
    assert!(resolve_web_dir_for_run(Some(&missing_web), &data_dir).is_err());
}
