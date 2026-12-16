use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub fn global_config_dir() -> Option<PathBuf> {
    std::env::var("XYLITOL_CONFIG_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("XDG_CONFIG_HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s).join("xylitol"))
        })
        .or_else(|| dirs::home_dir().map(|h| h.join(".config").join("xylitol")))
}

pub fn project_config_dir(start: &Path) -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("XYLITOL_PROJECT_DIR")
        && !dir.is_empty()
    {
        let project = PathBuf::from(dir).join(".xylitol");
        return project.is_dir().then_some(project);
    }
    let mut current = Some(start);
    while let Some(dir) = current {
        let project = dir.join(".xylitol");
        if project.is_dir() {
            return Some(project);
        }
        current = dir.parent();
    }
    None
}

pub fn config_file_in(dir: &Path) -> PathBuf {
    let yaml = dir.join("config.yaml");
    let yml = dir.join("config.yml");
    if yaml.is_file() {
        yaml
    } else if yml.is_file() {
        yml
    } else {
        yaml
    }
}

pub fn read_profile_workspaces_at(start: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(dir) = global_config_dir() {
        let base = dirs::home_dir().unwrap_or_else(|| dir.clone());
        out.extend(read_workspaces_file(&config_file_in(&dir), &base));
    }
    if let Some(dir) = project_config_dir(start) {
        let base = dir.parent().unwrap_or(&dir).to_path_buf();
        out.extend(read_workspaces_file(&config_file_in(&dir), &base));
    }
    let mut seen = HashSet::new();
    out.retain(|value| seen.insert(value.clone()));
    out
}

pub fn read_workspaces_file(path: &Path, base: &Path) -> Vec<String> {
    normalize_workspaces(read_workspaces_raw(path), base)
}

pub fn read_workspaces_raw(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = yaml_serde::from_str::<Value>(&text) else {
        log::warn!(
            target: "xylitol::workspaces",
            "workspace config unreadable: {}",
            path.display()
        );
        return Vec::new();
    };
    value
        .get("workspaces")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn normalize_workspaces(raw: Vec<String>, base: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for value in raw {
        if value.trim().is_empty() {
            continue;
        }
        let path = Path::new(&value);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.join(path)
        };
        let Ok(canonical) = path.canonicalize() else {
            log::warn!(
                target: "xylitol::workspaces",
                "workspace path skipped (cannot resolve): {}",
                path.display()
            );
            continue;
        };
        if !canonical.is_dir() {
            log::warn!(
                target: "xylitol::workspaces",
                "workspace path skipped (not a directory): {}",
                canonical.display()
            );
            continue;
        }
        let value = canonical.to_string_lossy().into_owned();
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

pub fn replace_workspaces_block(text: &str, workspaces: &[String]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let start = lines.iter().position(|line| {
        !line.starts_with(' ')
            && !line.starts_with('\t')
            && line.trim_start().starts_with("workspaces:")
    });
    let mut block = vec!["workspaces:".to_string()];
    block.extend(workspaces.iter().map(|value| {
        let quoted = serde_json::to_string(value).unwrap_or_else(|_| format!("{value:?}"));
        format!("  - {quoted}")
    }));
    let joined = if let Some(start) = start {
        let mut end = start + 1;
        let mut preserved = Vec::new();
        while end < lines.len() {
            let line = lines[end];
            if line.starts_with(' ') || line.starts_with('\t') {
                if line.trim_start().starts_with('#') {
                    preserved.push(line.to_string());
                }
                end += 1;
                continue;
            }
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                let mut next = end + 1;
                while next < lines.len()
                    && (lines[next].trim().is_empty() || lines[next].trim_start().starts_with('#'))
                {
                    next += 1;
                }
                if next < lines.len()
                    && (lines[next].starts_with(' ') || lines[next].starts_with('\t'))
                {
                    preserved.extend(lines[end..next].iter().map(|s| s.to_string()));
                    end = next;
                    continue;
                }
            }
            break;
        }
        block.extend(preserved);
        let mut out: Vec<String> = lines[..start].iter().map(|s| s.to_string()).collect();
        out.extend(block);
        out.extend(lines[end..].iter().map(|s| s.to_string()));
        out.join("\n")
    } else {
        let mut out = normalized;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&block.join("\n"));
        out.push('\n');
        out
    };
    let mut result = joined;
    if eol == "\r\n" {
        result = result.replace('\n', "\r\n");
    }
    if text.ends_with('\n') && !result.ends_with('\n') {
        result.push_str(eol);
    }
    result
}

pub fn write_project_workspaces_at(
    start: &Path,
    fallback_dir: &Path,
    workspaces: &[String],
) -> Result<(), String> {
    let dir = project_config_dir(start).unwrap_or_else(|| fallback_dir.join(".xylitol"));
    write_workspaces_file(&dir, workspaces)
}

pub fn write_workspaces_file(dir: &Path, workspaces: &[String]) -> Result<(), String> {
    let path = config_file_in(&dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("read workspace config: {e}")),
    };
    let updated = replace_workspaces_block(&text, workspaces);
    crate::credential::write_private_file(&path, &updated)
        .map_err(|e| format!("write workspace config: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn write_project_workspaces_creates_file_with_newline() {
        let dir = temp_dir("write");
        let workspace = dir.join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace dir");
        let canonical = workspace.canonicalize().expect("canonical");
        let canonical_string = canonical.to_string_lossy().into_owned();
        write_project_workspaces_at(&dir, &dir, std::slice::from_ref(&canonical_string))
            .expect("write");
        let path = dir.join(".xylitol/config.yaml");
        let text = std::fs::read_to_string(&path).expect("read config");
        assert!(text.contains("workspaces:"));
        assert!(text.ends_with('\n'));
        let read = read_profile_workspaces_at(&dir);
        assert!(read.iter().any(|value| value == &canonical_string));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_block_keeps_other_sections() {
        let text = "trust:\n  audit: true\nworkspaces:\n  - \"/old\"\n# keep\n";
        let updated = replace_workspaces_block(text, &["/new".into()]);
        assert!(updated.contains("trust:"));
        assert!(updated.contains("/new"));
        assert!(!updated.contains("/old"));
        assert!(updated.contains("# keep"));
    }
}
