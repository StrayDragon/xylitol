use std::path::Path;

use crate::cli::args::WorkspaceAction;
use xylitol_serve::workspaces::{
    config_file_in, normalize_workspaces, project_config_dir, read_profile_workspaces_at,
    read_workspaces_file, write_project_workspaces_at,
};

pub fn run(action: WorkspaceAction) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    match action {
        WorkspaceAction::List { json } => {
            let list = read_profile_workspaces_at(&cwd);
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
        WorkspaceAction::Add { path } => {
            let mut current = read_project(&cwd);
            let Some(resolved) = normalize_workspaces(vec![path], &cwd).into_iter().next() else {
                anyhow::bail!("workspace path does not resolve to a directory");
            };
            if current.contains(&resolved) {
                anyhow::bail!("workspace already present: {resolved}");
            }
            current.push(resolved);
            write(&cwd, &current)?;
            println!("added workspace");
        }
        WorkspaceAction::Remove { path } => {
            let target = normalize_workspaces(vec![path], &cwd);
            let Some(target) = target.first() else {
                anyhow::bail!("workspace path does not resolve to a directory");
            };
            let current = read_project(&cwd);
            let next: Vec<String> = current
                .iter()
                .filter(|value| *value != target)
                .cloned()
                .collect();
            if next.len() == current.len() {
                anyhow::bail!("workspace not found in project config: {target}");
            }
            write(&cwd, &next)?;
            println!("removed workspace");
        }
        WorkspaceAction::Set { paths } => {
            let requested = paths.len();
            let next = normalize_workspaces(paths, &cwd);
            if next.len() != requested {
                anyhow::bail!("one or more workspace paths do not resolve to a directory");
            }
            write(&cwd, &next)?;
            println!("workspaces updated");
        }
    }
    Ok(())
}

fn read_project(start: &Path) -> Vec<String> {
    let Some(dir) = project_config_dir(start) else {
        return Vec::new();
    };
    let base = dir.parent().unwrap_or(&dir).to_path_buf();
    read_workspaces_file(&config_file_in(&dir), &base)
}

fn write(start: &Path, workspaces: &[String]) -> anyhow::Result<()> {
    write_project_workspaces_at(start, start, workspaces).map_err(|e| anyhow::anyhow!(e))
}
