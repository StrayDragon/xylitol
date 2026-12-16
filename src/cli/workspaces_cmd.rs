use std::path::{Path, PathBuf};

use crate::cli::args::WorkspaceAction;
use xylitol_serve::workspaces::{
    config_file_in, global_config_dir, normalize_workspaces, project_config_dir,
    read_profile_workspaces_at, read_workspaces_file, read_workspaces_raw,
    write_project_workspaces_at, write_workspaces_file,
};

pub fn run(
    action: WorkspaceAction,
    project: Option<String>,
    init: bool,
    global: bool,
) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let explicit_project = project.is_some();
    let start = match project {
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_dir() {
                anyhow::bail!("project directory does not exist: {}", path.display());
            }
            path.canonicalize()?
        }
        None => cwd,
    };
    match action {
        WorkspaceAction::List { json, verbose } => {
            let global_list = read_global();
            let project_list = read_project_normalized(&start);
            if verbose {
                let mut seen = std::collections::HashSet::new();
                let rows: Vec<(&str, &String)> = global_list
                    .iter()
                    .map(|path| ("global", path))
                    .chain(project_list.iter().map(|path| ("project", path)))
                    .filter(|(_, path)| seen.insert((*path).clone()))
                    .collect();
                if json {
                    let value: Vec<_> = rows
                        .iter()
                        .map(|(source, path)| serde_json::json!({ "source": source, "path": path }))
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&value)?);
                } else if rows.is_empty() {
                    println!("no additional workspaces");
                } else {
                    for (source, path) in rows {
                        println!("[{source}] {path}");
                    }
                }
            } else {
                let list = read_profile_workspaces_at(&start);
                if json {
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else if list.is_empty() {
                    println!("no additional workspaces");
                } else {
                    for path in list {
                        println!("{path}");
                    }
                }
            }
        }
        WorkspaceAction::Add { path } => {
            let resolved = resolve_one(&path, &start)?;
            if global {
                let dir = global_dir()?;
                let mut current = read_workspaces_raw(&config_file_in(&dir));
                if read_global().contains(&resolved) {
                    anyhow::bail!("workspace already present in global config: {resolved}");
                }
                if read_project_normalized(&start).contains(&resolved) {
                    anyhow::bail!("workspace already configured in project: {resolved}");
                }
                current.push(resolved.clone());
                std::fs::create_dir_all(&dir)?;
                write_workspaces_file(&dir, &current).map_err(|e| anyhow::anyhow!(e))?;
                println!("added global workspace {resolved}");
                println!("wrote {}", config_file_in(&dir).display());
            } else {
                let dir = require_project(&start, init || explicit_project)?;
                let mut current = read_project_dir(&dir);
                if read_project_normalized(&start).contains(&resolved) {
                    anyhow::bail!("workspace already present in project config: {resolved}");
                }
                if read_global().contains(&resolved) {
                    anyhow::bail!("workspace already configured globally: {resolved}");
                }
                current.push(resolved.clone());
                write_to(&start, &current)?;
                println!("added workspace {resolved}");
                println!("wrote {}", config_file_in(&dir).display());
            }
        }
        WorkspaceAction::Remove { path } => {
            let target = resolve_target(&path, &start);
            if global {
                let dir = global_dir()?;
                let current = read_workspaces_raw(&config_file_in(&dir));
                let next: Vec<String> = current
                    .iter()
                    .filter(|value| *value != &target)
                    .cloned()
                    .collect();
                if next.len() == current.len() {
                    anyhow::bail!("workspace not found in global config: {target}");
                }
                write_workspaces_file(&dir, &next).map_err(|e| anyhow::anyhow!(e))?;
                println!("removed global workspace {target}");
                println!("wrote {}", config_file_in(&dir).display());
            } else {
                let dir = require_project(&start, init || explicit_project)?;
                let current = read_project_dir(&dir);
                let next: Vec<String> = current
                    .iter()
                    .filter(|value| *value != &target)
                    .cloned()
                    .collect();
                if next.len() == current.len() {
                    anyhow::bail!("workspace not found in project config: {target}");
                }
                write_to(&start, &next)?;
                println!("removed workspace {target}");
                println!("wrote {}", config_file_in(&dir).display());
            }
        }
    }
    Ok(())
}

fn global_dir() -> anyhow::Result<PathBuf> {
    global_config_dir().ok_or_else(|| anyhow::anyhow!("cannot resolve global config directory"))
}

fn require_project(start: &Path, init: bool) -> anyhow::Result<PathBuf> {
    if let Some(dir) = project_config_dir(start) {
        return Ok(dir);
    }
    if !init {
        anyhow::bail!(
            "no .xylitol project found at or above {}; pass --project <dir> or --init",
            start.display()
        );
    }
    let dir = start.join(".xylitol");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn read_project_normalized(start: &Path) -> Vec<String> {
    project_config_dir(start)
        .map(|dir| {
            let base = dir.parent().unwrap_or(&dir);
            read_workspaces_file(&config_file_in(&dir), base)
        })
        .unwrap_or_default()
}

fn read_project_dir(dir: &Path) -> Vec<String> {
    read_workspaces_raw(&config_file_in(dir))
}

fn read_global() -> Vec<String> {
    global_config_dir()
        .map(|dir| {
            let base = dirs::home_dir().unwrap_or_else(|| dir.clone());
            read_workspaces_file(&config_file_in(&dir), &base)
        })
        .unwrap_or_default()
}

fn resolve_one(path: &str, start: &Path) -> anyhow::Result<String> {
    normalize_workspaces(vec![path.to_string()], start)
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("workspace path does not resolve to a directory: {path}"))
}

fn resolve_target(path: &str, start: &Path) -> String {
    normalize_workspaces(vec![path.to_string()], start)
        .into_iter()
        .next()
        .unwrap_or_else(|| candidate(path, start))
}

fn candidate(path: &str, start: &Path) -> String {
    let path = Path::new(path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        start.join(path)
    };
    if let Ok(canonical) = absolute.canonicalize() {
        return canonical.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name())
        && let Ok(parent) = parent.canonicalize()
    {
        return parent.join(name).to_string_lossy().into_owned();
    }
    absolute.to_string_lossy().into_owned()
}

fn write_to(start: &Path, workspaces: &[String]) -> anyhow::Result<()> {
    write_project_workspaces_at(start, start, workspaces).map_err(|e| anyhow::anyhow!(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xylitol-cli-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    #[serial(workspace_global)]
    fn add_requires_project_or_init() {
        let dir = temp("no-init");
        let err = require_project(&dir, false).expect_err("must fail without a project");
        assert!(err.to_string().contains("no .xylitol"));
        let created = require_project(&dir, true).expect("init");
        assert_eq!(created, dir.join(".xylitol"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[serial(workspace_global)]
    fn add_with_init_creates_project_config() {
        let dir = temp("init");
        let workspace = dir.join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let canonical = workspace.canonicalize().expect("canonical");
        let canonical_string = canonical.to_string_lossy().into_owned();
        run(
            WorkspaceAction::Add {
                path: workspace.to_string_lossy().into_owned(),
            },
            Some(dir.to_string_lossy().into_owned()),
            true,
            false,
        )
        .expect("add");
        let text = std::fs::read_to_string(dir.join(".xylitol/config.yaml")).expect("config");
        assert!(text.contains(&canonical_string));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[serial(workspace_global)]
    fn add_rejects_duplicate() {
        let dir = temp("duplicate");
        let workspace = dir.join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let path = workspace.to_string_lossy().into_owned();
        run(
            WorkspaceAction::Add { path: path.clone() },
            Some(dir.to_string_lossy().into_owned()),
            true,
            false,
        )
        .expect("add");
        let err = run(
            WorkspaceAction::Add { path },
            Some(dir.to_string_lossy().into_owned()),
            false,
            false,
        )
        .expect_err("must reject duplicate");
        assert!(err.to_string().contains("already present"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[serial(workspace_global)]
    fn remove_deletes_stale_entry() {
        let dir = temp("stale");
        let workspace = dir.join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let path = workspace.to_string_lossy().into_owned();
        run(
            WorkspaceAction::Add { path: path.clone() },
            Some(dir.to_string_lossy().into_owned()),
            true,
            false,
        )
        .expect("add");
        std::fs::remove_dir_all(&workspace).expect("remove workspace dir");
        run(
            WorkspaceAction::Remove { path },
            Some(dir.to_string_lossy().into_owned()),
            false,
            false,
        )
        .expect("remove stale");
        let text = std::fs::read_to_string(dir.join(".xylitol/config.yaml")).expect("config");
        assert!(!text.contains("  - "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[serial(workspace_global)]
    fn global_add_and_remove_roundtrip() {
        let dir = temp("global");
        let config_dir = dir.join("config");
        std::fs::create_dir_all(&config_dir).expect("config dir");
        let workspace = dir.join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let path = workspace.to_string_lossy().into_owned();
        let previous = std::env::var("XYLITOL_CONFIG_DIR").ok();
        unsafe {
            std::env::set_var("XYLITOL_CONFIG_DIR", &config_dir);
        }
        run(
            WorkspaceAction::Add { path: path.clone() },
            Some(dir.to_string_lossy().into_owned()),
            false,
            true,
        )
        .expect("global add");
        let text = std::fs::read_to_string(config_dir.join("config.yaml")).expect("config");
        assert!(text.contains("  - "));
        run(
            WorkspaceAction::Remove { path },
            Some(dir.to_string_lossy().into_owned()),
            false,
            true,
        )
        .expect("global remove");
        let text = std::fs::read_to_string(config_dir.join("config.yaml")).expect("config");
        assert!(!text.contains("  - "));
        if let Some(previous) = previous {
            unsafe {
                std::env::set_var("XYLITOL_CONFIG_DIR", previous);
            }
        } else {
            unsafe {
                std::env::remove_var("XYLITOL_CONFIG_DIR");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
