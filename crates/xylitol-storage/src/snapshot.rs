//! 默认项目快照驱动：Git 隔离 `GIT_INDEX_FILE` 影子引用 + 非 Git 目录 CAS 清单优雅降级。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use uuid::Uuid;
use xylitol_sdk::*;

const DEFAULT_IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules", ".venv"];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CasWorkspaceManifest {
    schema_version: u32,
    files: BTreeMap<String, CasFileEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CasFileEntry {
    blake3: String,
    byte_len: u64,
}

/// V1 默认 `SnapshotDriver` 实现。
pub struct DefaultSnapshotDriver {
    cas: Arc<dyn CasStore>,
    tmp_dir: PathBuf,
}

impl DefaultSnapshotDriver {
    /// 构造快照驱动（需注入 `CasStore` 与隔离临时目录）。
    pub fn new(cas: Arc<dyn CasStore>, tmp_dir: PathBuf) -> Self {
        Self { cas, tmp_dir }
    }

    async fn is_git_repo(root: &Path) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "--git-dir"])
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    async fn capture_git(
        &self,
        req: &SnapshotCaptureRequest,
    ) -> Result<SnapshotAnchor, StorageError> {
        fs::create_dir_all(&self.tmp_dir).map_err(map_io_err)?;
        let isolated_index =
            self.tmp_dir
                .join(format!("git-idx-{}-{}.idx", req.thread_id, Uuid::now_v7()));
        let _cleanup = TempFileGuard(isolated_index.clone());

        let root = &req.effective_project_root;
        // ~keep 全程使用隔离 GIT_INDEX_FILE 与 GIT_WORK_TREE，绝不触碰用户 .git/index 与 HEAD。
        run_git_checked(
            root,
            &isolated_index,
            &["add", "-A"],
            "git add -A into isolated index",
        )
        .await?;

        let tree_oid = run_git_checked(
            root,
            &isolated_index,
            &["write-tree"],
            "git write-tree from isolated index",
        )
        .await?
        .trim()
        .to_owned();

        let mut commit_args: Vec<String> = vec!["commit-tree".into(), tree_oid];
        if let Some(ref parent) = req.parent_anchor
            && parent.backend == SnapshotBackend::GitShadowIndex
        {
            commit_args.push("-p".into());
            commit_args.push(parent.object_ref.clone());
        }
        commit_args.push("-m".into());
        commit_args.push(format!(
            "xylitol checkpoint {}/{}",
            req.thread_id, req.thread_seq
        ));

        let commit_oid = run_git_commit_tree(root, &isolated_index, &commit_args)
            .await?
            .trim()
            .to_owned();

        let ref_name = format!(
            "refs/agent/checkpoints/{}/{}",
            req.thread_id, req.thread_seq
        );
        run_git_checked(
            root,
            &isolated_index,
            &["update-ref", &ref_name, &commit_oid],
            "git update-ref shadow checkpoint",
        )
        .await?;

        let head_oid = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()
            .await
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());

        Ok(SnapshotAnchor {
            backend: SnapshotBackend::GitShadowIndex,
            object_ref: commit_oid,
            git_ref_name: Some(ref_name),
            git_head_oid: head_oid,
            captured_at_ms: now_ms(),
        })
    }

    async fn rewind_git(
        &self,
        req: &SnapshotRewindRequest,
    ) -> Result<SnapshotRewindReceipt, StorageError> {
        fs::create_dir_all(&self.tmp_dir).map_err(map_io_err)?;
        let current_idx = self.tmp_dir.join(format!("git-cur-{}.idx", Uuid::now_v7()));
        let target_idx = self.tmp_dir.join(format!("git-tgt-{}.idx", Uuid::now_v7()));
        let _g1 = TempFileGuard(current_idx.clone());
        let _g2 = TempFileGuard(target_idx.clone());

        let root = &req.effective_project_root;
        run_git_checked(root, &current_idx, &["add", "-A"], "capture current index").await?;
        let current_tree =
            run_git_checked(root, &current_idx, &["write-tree"], "write current tree")
                .await?
                .trim()
                .to_owned();

        let diff = git_diff_trees(root, &current_tree, &req.target_anchor.object_ref).await?;

        run_git_checked(
            root,
            &target_idx,
            &["read-tree", &req.target_anchor.object_ref],
            "read target tree into isolated index",
        )
        .await?;

        let allowed_paths: Option<BTreeSet<PathBuf>> = match &req.scope {
            RewindScope::FullProject => None,
            RewindScope::SelectedPaths { paths } => Some(paths.iter().cloned().collect()),
        };

        // ~keep 删除当前工作区新增但目标快照不存在的非忽略文件，保留 .git/ 与构建缓存。
        for rel in &diff.deleted {
            if let Some(ref filter) = allowed_paths
                && !filter.contains(rel)
            {
                continue;
            }
            let full = root.join(rel);
            if full.exists() {
                let _ = fs::remove_file(&full);
            }
        }

        match &req.scope {
            RewindScope::FullProject => {
                run_git_checked(
                    root,
                    &target_idx,
                    &["checkout-index", "-a", "-f"],
                    "checkout target snapshot files",
                )
                .await?;
            }
            RewindScope::SelectedPaths { paths } => {
                let mut args: Vec<String> = vec!["checkout-index".into(), "-f".into(), "--".into()];
                for p in paths {
                    if !diff.deleted.contains(p) {
                        args.push(p.to_string_lossy().into_owned());
                    }
                }
                if args.len() > 3 {
                    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    run_git_checked(root, &target_idx, &arg_refs, "checkout selected paths")
                        .await?;
                }
            }
        }

        Ok(SnapshotRewindReceipt {
            restored_anchor: req.target_anchor.clone(),
            diff_summary: diff,
        })
    }

    async fn capture_cas_manifest(
        &self,
        req: &SnapshotCaptureRequest,
    ) -> Result<SnapshotAnchor, StorageError> {
        let root = req.effective_project_root.clone();
        let files_on_disk = tokio::task::spawn_blocking(move || collect_regular_files(&root))
            .await
            .map_err(|e| StorageError::Io(e.to_string()))??;

        let mut entries = BTreeMap::new();
        for (rel, full_path) in files_on_disk {
            let bytes = tokio::fs::read(&full_path).await.map_err(map_io_err)?;
            let cas_ref = self
                .cas
                .put_bytes(&bytes, "application/octet-stream")
                .await?;
            entries.insert(
                rel,
                CasFileEntry {
                    blake3: cas_ref.blake3,
                    byte_len: cas_ref.byte_len,
                },
            );
        }

        let manifest = CasWorkspaceManifest {
            schema_version: 1,
            files: entries,
        };
        let manifest_bytes =
            serde_json::to_vec(&manifest).map_err(|e| StorageError::Backend(e.to_string()))?;
        let manifest_ref = self
            .cas
            .put_bytes(&manifest_bytes, "application/json")
            .await?;

        Ok(SnapshotAnchor {
            backend: SnapshotBackend::CasManifest,
            object_ref: manifest_ref.blake3,
            git_ref_name: None,
            git_head_oid: None,
            captured_at_ms: now_ms(),
        })
    }

    async fn load_cas_manifest(
        &self,
        anchor: &SnapshotAnchor,
    ) -> Result<CasWorkspaceManifest, StorageError> {
        let bytes = self
            .cas
            .get_bytes(&anchor.object_ref)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("cas manifest {}", anchor.object_ref)))?;
        serde_json::from_slice(&bytes).map_err(|e| StorageError::Backend(e.to_string()))
    }

    async fn rewind_cas_manifest(
        &self,
        req: &SnapshotRewindRequest,
    ) -> Result<SnapshotRewindReceipt, StorageError> {
        let target = self.load_cas_manifest(&req.target_anchor).await?;
        let root = req.effective_project_root.clone();
        let current_files = tokio::task::spawn_blocking(move || collect_regular_files(&root))
            .await
            .map_err(|e| StorageError::Io(e.to_string()))??;

        let allowed: Option<BTreeSet<String>> = match &req.scope {
            RewindScope::FullProject => None,
            RewindScope::SelectedPaths { paths } => Some(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .collect(),
            ),
        };

        let mut diff = ProjectDiffSummary::default();
        let mut current_map: BTreeMap<String, PathBuf> = BTreeMap::new();
        for (rel, full) in current_files {
            current_map.insert(rel, full);
        }

        for (rel, full) in &current_map {
            if !target.files.contains_key(rel) {
                if let Some(ref filter) = allowed
                    && !filter.contains(rel)
                {
                    continue;
                }
                let _ = tokio::fs::remove_file(full).await;
                diff.deleted.push(PathBuf::from(rel));
            }
        }

        for (rel, entry) in &target.files {
            if let Some(ref filter) = allowed
                && !filter.contains(rel)
            {
                continue;
            }
            let full = req.effective_project_root.join(rel);
            let existed = current_map.contains_key(rel);
            let needs_write = if existed {
                tokio::fs::read(&full)
                    .await
                    .map(|b| blake3::hash(&b).to_hex().as_str() != entry.blake3)
                    .unwrap_or(true)
            } else {
                true
            };
            if needs_write {
                let bytes =
                    self.cas.get_bytes(&entry.blake3).await?.ok_or_else(|| {
                        StorageError::NotFound(format!("cas blob {}", entry.blake3))
                    })?;
                if let Some(parent) = full.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(map_io_err)?;
                }
                tokio::fs::write(&full, bytes).await.map_err(map_io_err)?;
                if existed {
                    diff.modified.push(PathBuf::from(rel));
                } else {
                    diff.added.push(PathBuf::from(rel));
                }
            }
        }

        Ok(SnapshotRewindReceipt {
            restored_anchor: req.target_anchor.clone(),
            diff_summary: diff,
        })
    }
}

#[async_trait]
impl SnapshotDriver for DefaultSnapshotDriver {
    async fn capture(&self, req: SnapshotCaptureRequest) -> Result<SnapshotAnchor, StorageError> {
        if Self::is_git_repo(&req.effective_project_root).await {
            self.capture_git(&req).await
        } else {
            self.capture_cas_manifest(&req).await
        }
    }

    async fn rewind(
        &self,
        req: SnapshotRewindRequest,
    ) -> Result<SnapshotRewindReceipt, StorageError> {
        match req.target_anchor.backend {
            SnapshotBackend::GitShadowIndex => self.rewind_git(&req).await,
            SnapshotBackend::CasManifest => self.rewind_cas_manifest(&req).await,
        }
    }

    async fn diff_summary(
        &self,
        effective_project_root: &Path,
        from: &SnapshotAnchor,
        to: &SnapshotAnchor,
    ) -> Result<ProjectDiffSummary, StorageError> {
        match (from.backend, to.backend) {
            (SnapshotBackend::GitShadowIndex, SnapshotBackend::GitShadowIndex) => {
                git_diff_trees(effective_project_root, &from.object_ref, &to.object_ref).await
            }
            (SnapshotBackend::CasManifest, SnapshotBackend::CasManifest) => {
                let a = self.load_cas_manifest(from).await?;
                let b = self.load_cas_manifest(to).await?;
                Ok(diff_cas_manifests(&a, &b))
            }
            _ => Err(StorageError::InvariantViolation(
                "cannot diff snapshots from different backends".into(),
            )),
        }
    }
}

fn diff_cas_manifests(
    from: &CasWorkspaceManifest,
    to: &CasWorkspaceManifest,
) -> ProjectDiffSummary {
    let mut diff = ProjectDiffSummary::default();
    for (path, entry) in &to.files {
        match from.files.get(path) {
            None => diff.added.push(PathBuf::from(path)),
            Some(prev) if prev != entry => diff.modified.push(PathBuf::from(path)),
            _ => {}
        }
    }
    for path in from.files.keys() {
        if !to.files.contains_key(path) {
            diff.deleted.push(PathBuf::from(path));
        }
    }
    diff
}

async fn git_diff_trees(
    root: &Path,
    from_oid: &str,
    to_oid: &str,
) -> Result<ProjectDiffSummary, StorageError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "diff-tree",
            "-r",
            "--name-status",
            "--no-renames",
            from_oid,
            to_oid,
        ])
        .output()
        .await
        .map_err(map_io_err)?;
    if !output.status.success() {
        return Err(StorageError::Backend(format!(
            "git diff-tree failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    let mut diff = ProjectDiffSummary::default();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut parts = line.splitn(2, '\t');
        let Some(code) = parts.next() else { continue };
        let Some(path) = parts.next() else { continue };
        match code.chars().next() {
            Some('A') => diff.added.push(PathBuf::from(path)),
            Some('M') => diff.modified.push(PathBuf::from(path)),
            Some('D') => diff.deleted.push(PathBuf::from(path)),
            _ => {}
        }
    }
    Ok(diff)
}

async fn run_git_checked(
    root: &Path,
    isolated_index: &Path,
    args: &[&str],
    context: &str,
) -> Result<String, StorageError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .env("GIT_INDEX_FILE", isolated_index)
        .env("GIT_WORK_TREE", root)
        .args(args)
        .output()
        .await
        .map_err(map_io_err)?;
    if !output.status.success() {
        return Err(StorageError::Backend(format!(
            "{context} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn run_git_commit_tree(
    root: &Path,
    isolated_index: &Path,
    args: &[String],
) -> Result<String, StorageError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .env("GIT_INDEX_FILE", isolated_index)
        .env("GIT_WORK_TREE", root)
        .env("GIT_AUTHOR_NAME", "xylitol")
        .env("GIT_AUTHOR_EMAIL", "xylitol@local")
        .env("GIT_COMMITTER_NAME", "xylitol")
        .env("GIT_COMMITTER_EMAIL", "xylitol@local")
        .args(args)
        .output()
        .await
        .map_err(map_io_err)?;
    if !output.status.success() {
        return Err(StorageError::Backend(format!(
            "git commit-tree failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn collect_regular_files(root: &Path) -> Result<Vec<(String, PathBuf)>, StorageError> {
    let mut out = Vec::new();
    walk_dir(root, root, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), StorageError> {
    for entry in fs::read_dir(dir).map_err(map_io_err)? {
        let entry = entry.map_err(map_io_err)?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(map_io_err)?;
        if file_type.is_dir() {
            let name = entry.file_name();
            if DEFAULT_IGNORED_DIRS.iter().any(|d| name == *d) {
                continue;
            }
            walk_dir(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| StorageError::Io(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn map_io_err(err: std::io::Error) -> StorageError {
    StorageError::Io(err.to_string())
}
