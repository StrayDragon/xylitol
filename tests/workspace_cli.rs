use std::path::{Path, PathBuf};
use std::process::Command;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xylitol-workspace-cli-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_xylitol")
}

fn write_workspaces(path: &Path, workspaces: &[&Path]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("config parent");
    }
    let mut text = String::from("workspaces:\n");
    for workspace in workspaces {
        text.push_str(&format!("  - \"{}\"\n", workspace.display()));
    }
    std::fs::write(path, text).expect("write config");
}

fn run(args: &[&str], config_dir: &Path) -> std::process::Output {
    Command::new(bin())
        .args(args)
        .env("XYLITOL_CONFIG_DIR", config_dir)
        .output()
        .expect("run xylitol")
}

#[test]
fn list_verbose_labels_global_and_project_sources() {
    let dir = temp("verbose");
    let config_dir = dir.join("config");
    let global_ws = dir.join("global-ws");
    let project_ws = dir.join("project-ws");
    std::fs::create_dir_all(&global_ws).expect("global ws");
    std::fs::create_dir_all(&project_ws).expect("project ws");
    write_workspaces(&config_dir.join("config.yaml"), &[&global_ws]);
    write_workspaces(&dir.join(".xylitol/config.yaml"), &[&project_ws]);
    let output = run(
        &[
            "workspace",
            "--project",
            dir.to_str().unwrap(),
            "list",
            "--verbose",
        ],
        &config_dir,
    );
    assert!(output.status.success(), "list failed: {output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let global_ws = global_ws.canonicalize().expect("canonical global");
    let project_ws = project_ws.canonicalize().expect("canonical project");
    assert!(
        stdout.contains(&format!("[global] {}", global_ws.display())),
        "missing global source: {stdout}"
    );
    assert!(
        stdout.contains(&format!("[project] {}", project_ws.display())),
        "missing project source: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn list_verbose_json_emits_source_and_path() {
    let dir = temp("json");
    let config_dir = dir.join("config");
    let global_ws = dir.join("global-ws");
    std::fs::create_dir_all(&global_ws).expect("global ws");
    write_workspaces(&config_dir.join("config.yaml"), &[&global_ws]);
    let output = run(
        &[
            "workspace",
            "--project",
            dir.to_str().unwrap(),
            "list",
            "--verbose",
            "--json",
        ],
        &config_dir,
    );
    assert!(output.status.success(), "json list failed: {output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\"source\": \"global\""), "{stdout}");
    assert!(
        stdout.contains(&global_ws.display().to_string()),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_rejects_duplicates_across_layers() {
    let dir = temp("cross-layer");
    let config_dir = dir.join("config");
    let workspace = dir.join("ws");
    std::fs::create_dir_all(&workspace).expect("ws");
    write_workspaces(&dir.join(".xylitol/config.yaml"), &[&workspace]);

    let project_duplicate = run(
        &[
            "workspace",
            "--project",
            dir.to_str().unwrap(),
            "add",
            workspace.to_str().unwrap(),
        ],
        &config_dir,
    );
    assert!(!project_duplicate.status.success());
    assert!(
        String::from_utf8_lossy(&project_duplicate.stderr).contains("already present in project"),
        "{project_duplicate:?}"
    );

    let global_vs_project = run(
        &[
            "workspace",
            "--project",
            dir.to_str().unwrap(),
            "--global",
            "add",
            workspace.to_str().unwrap(),
        ],
        &config_dir,
    );
    assert!(!global_vs_project.status.success());
    assert!(
        String::from_utf8_lossy(&global_vs_project.stderr)
            .contains("already configured in project"),
        "{global_vs_project:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn global_add_writes_canonical_path() {
    let dir = temp("global-add");
    let config_dir = dir.join("config");
    let workspace = dir.join("ws");
    std::fs::create_dir_all(&workspace).expect("ws");
    let output = run(
        &[
            "workspace",
            "--project",
            dir.to_str().unwrap(),
            "--global",
            "add",
            workspace.to_str().unwrap(),
        ],
        &config_dir,
    );
    assert!(output.status.success(), "global add failed: {output:?}");
    let text = std::fs::read_to_string(config_dir.join("config.yaml")).expect("global config");
    let canonical = workspace.canonicalize().expect("canonical");
    assert!(text.contains(&canonical.display().to_string()), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
