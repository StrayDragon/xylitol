//! Git 状态传感器：直读 `.git` 目录或 worktree 文件，零 `git` 子进程调用。

use crate::assembly::HostError;
use crate::sensors::envelope::{
    ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext, previous_context_delta,
};
use async_trait::async_trait;
use std::fs;
use std::path::{Path, PathBuf};

/// 直读 Git HEAD / ref 的只读环境传感器。
#[derive(Debug, Default)]
pub struct GitStateSensor;

impl GitStateSensor {
    /// 构造 Git 状态传感器。
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl ContextSensor for GitStateSensor {
    fn id(&self) -> &str {
        "git_state"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let Some((branch, oid)) = read_head(ctx.effective_project_root) else {
            return Ok(Vec::new());
        };
        let rendered_text = match &branch {
            Some(branch) => format!("Git HEAD: branch '{branch}' at {oid}"),
            None => format!("Git HEAD: detached at {oid}"),
        };
        let previous = previous_context_delta(ctx.epoch_facts, ctx.active_epoch, "git:head");
        if let Some(previous) = &previous {
            let same_from_meta = previous
                .get("meta")
                .and_then(|meta| {
                    let old_oid = meta.get("oid")?.as_str()?;
                    let old_branch = match meta.get("branch")? {
                        serde_json::Value::String(s) => Some(s.as_str()),
                        serde_json::Value::Null => None,
                        _ => return None,
                    };
                    Some(old_oid == oid && old_branch == branch.as_deref())
                })
                .unwrap_or(false);
            let same_from_text = previous.get("meta").is_none()
                && previous.get("rendered_text").and_then(|v| v.as_str())
                    == Some(rendered_text.as_str());
            if same_from_meta || same_from_text {
                return Ok(Vec::new());
            }
        }
        let action = if previous.is_some() {
            DeltaAction::Supersede
        } else {
            DeltaAction::Update
        };
        let content_hash = blake3::hash(rendered_text.as_bytes()).to_hex().to_string();
        let meta = serde_json::json!({
            "branch": branch,
            "oid": oid,
        });
        Ok(vec![ContextDeltaEnvelope {
            key: "git:head".into(),
            action,
            content_hash,
            rendered_text,
            meta: Some(meta),
        }])
    }
}

fn read_head(root: &Path) -> Option<(Option<String>, String)> {
    let git_dir = resolve_git_dir(root)?;
    let common_dir = resolve_common_dir(&git_dir);
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    if head.is_empty() {
        return None;
    }
    if let Some(ref_name) = head.strip_prefix("ref:") {
        let ref_name = ref_name.trim();
        let oid = read_ref(&git_dir, &common_dir, ref_name)?;
        let branch = ref_name
            .strip_prefix("refs/heads/")
            .unwrap_or(ref_name)
            .to_owned();
        return Some((Some(branch), oid));
    }
    Some((None, head.to_owned()))
}

fn resolve_git_dir(root: &Path) -> Option<PathBuf> {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if !dot_git.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&dot_git).ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("gitdir:") {
            let path = PathBuf::from(rest.trim());
            return Some(if path.is_absolute() {
                path
            } else {
                root.join(path)
            });
        }
    }
    None
}

fn resolve_common_dir(git_dir: &Path) -> PathBuf {
    let commondir_file = git_dir.join("commondir");
    if let Ok(raw) = fs::read_to_string(&commondir_file) {
        let path = PathBuf::from(raw.trim());
        if !path.as_os_str().is_empty() {
            return if path.is_absolute() {
                path
            } else {
                git_dir.join(path)
            };
        }
    }
    git_dir.to_path_buf()
}

fn read_ref(git_dir: &Path, common_dir: &Path, ref_name: &str) -> Option<String> {
    for base in [common_dir, git_dir] {
        if let Ok(raw) = fs::read_to_string(base.join(ref_name)) {
            let oid = raw.trim();
            if !oid.is_empty() {
                return Some(oid.to_owned());
            }
        }
    }
    for base in [common_dir, git_dir] {
        if let Ok(raw) = fs::read_to_string(base.join("packed-refs")) {
            for line in raw.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(oid), Some(name)) = (parts.next(), parts.next())
                    && name == ref_name
                {
                    return Some(oid.to_owned());
                }
            }
        }
    }
    None
}
