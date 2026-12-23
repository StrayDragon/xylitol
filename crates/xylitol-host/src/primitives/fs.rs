//! `host.fs.*` 原语：读、写、stat、列目录、glob 与文本搜索，全部锚定项目根。

use super::path_guard::{resolve_existing_ancestor, resolve_read_path_with_lexical};
use super::{HostPrimitives, PrimitiveContext, PrimitiveError, TouchedFileEvent};
use globset::Glob;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

const BINARY_PROBE_BYTES: usize = 8192;
const DEFAULT_LINE_OFFSET: usize = 0;

/// `host.fs.read` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsReadRequest {
    pub path: String,
    #[serde(default)]
    pub offset_lines: Option<usize>,
    #[serde(default)]
    pub limit_lines: Option<usize>,
    #[serde(default)]
    pub max_bytes: Option<usize>,
    #[serde(default)]
    pub spill_to_cas: Option<bool>,
}

/// `host.fs.read` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsReadResponse {
    pub content: String,
    pub total_lines: usize,
    pub truncated: bool,
    pub byte_len: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cas_ref: Option<xylitol_sdk::CasRef>,
}

/// `host.fs.write` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsWriteRequest {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub create_dirs: Option<bool>,
    #[serde(default)]
    pub atomic: Option<bool>,
}

/// `host.fs.write` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsWriteResponse {
    pub bytes_written: usize,
    pub path: String,
}

/// `host.fs.stat` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsStatRequest {
    pub path: String,
}

/// `host.fs.stat` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsStatResponse {
    pub exists: bool,
    pub is_file: bool,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub byte_len: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
}

/// `host.fs.list` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsListRequest {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub max_entries: Option<usize>,
}

/// 目录项摘要。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsListEntry {
    pub name: String,
    pub kind: String,
    pub byte_len: u64,
}

/// `host.fs.list` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsListResponse {
    pub entries: Vec<FsListEntry>,
    pub truncated: bool,
}

/// `host.fs.glob` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsGlobRequest {
    pub pattern: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub max_results: Option<usize>,
}

/// `host.fs.glob` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsGlobResponse {
    pub matches: Vec<String>,
    pub truncated: bool,
}

/// `host.fs.search` 入参。
#[derive(Debug, Clone, Deserialize)]
pub struct FsSearchRequest {
    pub pattern: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub glob: Option<String>,
    #[serde(default)]
    pub regex: Option<bool>,
    #[serde(default)]
    pub max_matches: Option<usize>,
    #[serde(default)]
    pub context_lines: Option<usize>,
}

/// 单条搜索命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsSearchMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// `host.fs.search` 出参。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsSearchResponse {
    pub matches: Vec<FsSearchMatch>,
    pub truncated: bool,
}

impl HostPrimitives {
    /// 读取项目内文件；默认 256 KiB、硬顶 1 MiB，支持行区间与可选 CAS 溢写。
    pub async fn fs_read(
        &self,
        ctx: &PrimitiveContext,
        req: FsReadRequest,
    ) -> Result<FsReadResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let (root, _lexical, canonical) =
            resolve_read_path_with_lexical(&ctx.effective_project_root, &req.path)?;
        let metadata = fs::metadata(&canonical)
            .map_err(|error| PrimitiveError::Io(format!("stat `{}`: {error}", req.path)))?;
        if metadata.is_dir() {
            return Err(PrimitiveError::InvalidArgument(format!(
                "path `{}` is a directory",
                req.path
            )));
        }
        let hard_cap = self.limits.fs_read_hard_bytes;
        let requested_cap = req
            .max_bytes
            .unwrap_or(self.limits.fs_read_default_bytes)
            .clamp(1, hard_cap);
        let file_len = metadata.len();
        let mut raw = Vec::with_capacity((file_len as usize).min(hard_cap));
        File::open(&canonical)
            .and_then(|file| file.take(hard_cap as u64).read_to_end(&mut raw))
            .map_err(|error| PrimitiveError::Io(format!("read `{}`: {error}", req.path)))?;
        let file_truncated = file_len > raw.len() as u64;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let total_lines = lines.len();
        let offset = req.offset_lines.unwrap_or(DEFAULT_LINE_OFFSET);
        let end = match req.limit_lines {
            Some(limit) => offset.saturating_add(limit).min(total_lines),
            None => total_lines,
        };
        let mut content = if offset >= total_lines {
            String::new()
        } else {
            lines[offset..end].concat()
        };
        let mut truncated = file_truncated || (req.limit_lines.is_some() && end < total_lines);
        let (bounded, cut) = truncate_utf8(&content, requested_cap);
        content = bounded;
        truncated |= cut;
        let cas_ref = if req.spill_to_cas.unwrap_or(false) {
            Some(
                ctx.cas
                    .put_bytes(content.as_bytes(), "text/plain")
                    .await
                    .map_err(|error| PrimitiveError::Cas(error.to_string()))?,
            )
        } else {
            None
        };
        let content_hash = if file_truncated {
            let mut hasher = blake3::Hasher::new();
            hasher.update(&raw);
            hasher.update(&file_len.to_le_bytes());
            hasher.finalize().to_hex().to_string()
        } else {
            blake3::hash(&raw).to_hex().to_string()
        };
        let rel_path = canonical
            .strip_prefix(&root)
            .unwrap_or(&canonical)
            .to_path_buf();
        let baseline_cas_ref = if offset == 0 && !truncated {
            cas_ref.clone()
        } else {
            None
        };
        self.record_touched_file(TouchedFileEvent {
            thread_id: ctx.thread_id.clone(),
            rel_path,
            baseline_cas_ref,
            stat_mtime_ns: mtime_ns(&metadata),
            stat_len: metadata.len(),
            content_hash,
        });
        Ok(FsReadResponse {
            content,
            total_lines,
            truncated,
            byte_len: file_len as usize,
            cas_ref,
        })
    }

    /// 写入项目内文件；硬顶 4 MiB，默认同目录临时文件 + 原子 `rename`。
    pub async fn fs_write(
        &self,
        ctx: &PrimitiveContext,
        req: FsWriteRequest,
    ) -> Result<FsWriteResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let bytes = req.content.as_bytes();
        if bytes.len() > self.limits.fs_write_hard_bytes {
            return Err(PrimitiveError::LimitExceeded(format!(
                "write payload {} bytes exceeds {} byte limit",
                bytes.len(),
                self.limits.fs_write_hard_bytes
            )));
        }
        let guarded = resolve_existing_ancestor(&ctx.effective_project_root, &req.path)?;
        if guarded.relative.as_os_str().is_empty() {
            return Err(PrimitiveError::InvalidArgument(
                "write path must name a file".into(),
            ));
        }
        let root = guarded.root;
        let target = guarded.resolved;
        if let Ok(metadata) = fs::symlink_metadata(&target)
            && metadata.is_dir()
        {
            return Err(PrimitiveError::InvalidArgument(format!(
                "path `{}` is a directory",
                req.path
            )));
        }
        let parent = target.parent().ok_or_else(|| {
            PrimitiveError::InvalidArgument(format!("path `{}` has no parent", req.path))
        })?;
        if req.create_dirs.unwrap_or(true) {
            fs::create_dir_all(parent).map_err(|error| {
                PrimitiveError::Io(format!("create `{}`: {error}", parent.display()))
            })?;
        } else if !parent.is_dir() {
            return Err(PrimitiveError::NotFound(format!(
                "parent directory `{}` does not exist",
                parent.display()
            )));
        }
        if req.atomic.unwrap_or(true) {
            write_atomic(&target, bytes)?;
        } else {
            fs::write(&target, bytes)
                .map_err(|error| PrimitiveError::Io(format!("write `{}`: {error}", req.path)))?;
        }
        let metadata = fs::metadata(&target)
            .map_err(|error| PrimitiveError::Io(format!("stat written `{}`: {error}", req.path)))?;
        let rel_path = target.strip_prefix(&root).unwrap_or(&target).to_path_buf();
        self.record_touched_file(TouchedFileEvent {
            thread_id: ctx.thread_id.clone(),
            rel_path: rel_path.clone(),
            baseline_cas_ref: None,
            stat_mtime_ns: mtime_ns(&metadata),
            stat_len: metadata.len(),
            content_hash: blake3::hash(bytes).to_hex().to_string(),
        });
        Ok(FsWriteResponse {
            bytes_written: bytes.len(),
            path: forward_slash(&rel_path),
        })
    }

    /// 返回路径元数据；越界或指向根外的 symlink 直接拒斥，避免泄露外部存在性。
    pub fn fs_stat(
        &self,
        ctx: &PrimitiveContext,
        req: FsStatRequest,
    ) -> Result<FsStatResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let guarded = resolve_existing_ancestor(&ctx.effective_project_root, &req.path)?;
        let lexical_meta = match fs::symlink_metadata(&guarded.lexical) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(FsStatResponse {
                    exists: false,
                    is_file: false,
                    is_dir: false,
                    is_symlink: false,
                    byte_len: 0,
                    mtime_ms: None,
                });
            }
            Err(error) => {
                return Err(PrimitiveError::Io(format!("stat `{}`: {error}", req.path)));
            }
        };
        let is_symlink = lexical_meta.file_type().is_symlink();
        let metadata = if is_symlink {
            fs::metadata(&guarded.lexical).map_err(|error| {
                PrimitiveError::PathOutsideProjectRoot(format!(
                    "path `{}` traverses an unresolvable symlink: {error}",
                    req.path
                ))
            })?
        } else {
            lexical_meta
        };
        Ok(FsStatResponse {
            exists: true,
            is_file: metadata.is_file(),
            is_dir: metadata.is_dir(),
            is_symlink,
            byte_len: metadata.len(),
            mtime_ms: metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .and_then(|duration| i64::try_from(duration.as_millis()).ok()),
        })
    }

    /// 列出目录项，跳过 `.git/` 与指向根外的 symlink。
    pub fn fs_list(
        &self,
        ctx: &PrimitiveContext,
        req: FsListRequest,
    ) -> Result<FsListResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let path = req.path.unwrap_or_else(|| ".".into());
        let (root, _lexical, canonical) =
            resolve_read_path_with_lexical(&ctx.effective_project_root, &path)?;
        let metadata = fs::metadata(&canonical)
            .map_err(|error| PrimitiveError::Io(format!("stat `{path}`: {error}")))?;
        if !metadata.is_dir() {
            return Err(PrimitiveError::InvalidArgument(format!(
                "path `{path}` is not a directory"
            )));
        }
        let max_entries = req
            .max_entries
            .unwrap_or(self.limits.fs_list_default_entries)
            .min(self.limits.fs_list_hard_entries);
        let mut children: Vec<_> = fs::read_dir(&canonical)
            .map_err(|error| PrimitiveError::Io(format!("list `{path}`: {error}")))?
            .filter_map(Result::ok)
            .collect();
        children.sort_by_key(|entry| entry.file_name());
        let mut entries = Vec::new();
        let mut truncated = false;
        for child in children {
            ensure_not_cancelled(ctx)?;
            let name = child.file_name().to_string_lossy().into_owned();
            if name == ".git" {
                continue;
            }
            let child_path = child.path();
            let meta = match fs::symlink_metadata(&child_path) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            let is_symlink = meta.file_type().is_symlink();
            if is_symlink && !symlink_stays_in_root(&child_path, &root) {
                continue;
            }
            let followed = if is_symlink {
                match fs::metadata(&child_path) {
                    Ok(meta) => meta,
                    Err(_) => continue,
                }
            } else {
                meta
            };
            let kind = if is_symlink {
                "symlink"
            } else if followed.is_file() {
                "file"
            } else if followed.is_dir() {
                "dir"
            } else {
                "other"
            };
            if entries.len() >= max_entries {
                truncated = true;
                break;
            }
            entries.push(FsListEntry {
                name,
                kind: kind.to_owned(),
                byte_len: if followed.is_file() {
                    followed.len()
                } else {
                    0
                },
            });
        }
        Ok(FsListResponse { entries, truncated })
    }

    /// 以 glob 匹配项目内路径；跳过 `.git/` 与指向根外的 symlink，响应取消。
    pub fn fs_glob(
        &self,
        ctx: &PrimitiveContext,
        req: FsGlobRequest,
    ) -> Result<FsGlobResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let matcher = Glob::new(&req.pattern)
            .map_err(|error| PrimitiveError::InvalidArgument(format!("invalid glob: {error}")))?
            .compile_matcher();
        let cwd_raw = req.cwd.unwrap_or_else(|| ".".into());
        let (root, _lexical, cwd) =
            resolve_read_path_with_lexical(&ctx.effective_project_root, &cwd_raw)?;
        if !cwd.is_dir() {
            return Err(PrimitiveError::InvalidArgument(format!(
                "cwd `{cwd_raw}` is not a directory"
            )));
        }
        let max_results = req
            .max_results
            .unwrap_or(self.limits.fs_glob_hard_results)
            .min(self.limits.fs_glob_hard_results);
        let mut matches = Vec::new();
        let mut truncated = false;
        let walker = WalkDir::new(&cwd)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.file_name() != ".git");
        for entry in walker {
            ensure_not_cancelled(ctx)?;
            let Ok(entry) = entry else { continue };
            if entry.path() == cwd {
                continue;
            }
            if entry.file_type().is_symlink() && !symlink_stays_in_root(entry.path(), &root) {
                continue;
            }
            let rel_to_cwd = entry
                .path()
                .strip_prefix(&cwd)
                .unwrap_or(entry.path())
                .to_path_buf();
            let rel_str = forward_slash(&rel_to_cwd);
            if !matcher.is_match(&rel_str) {
                continue;
            }
            if matches.len() >= max_results {
                truncated = true;
                break;
            }
            let root_rel = entry
                .path()
                .strip_prefix(&root)
                .unwrap_or(entry.path())
                .to_path_buf();
            matches.push(forward_slash(&root_rel));
        }
        matches.sort();
        Ok(FsGlobResponse { matches, truncated })
    }

    /// 在项目内按文本或正则搜索；跳过二进制文件、`.git/` 与越界 symlink。
    pub fn fs_search(
        &self,
        ctx: &PrimitiveContext,
        req: FsSearchRequest,
    ) -> Result<FsSearchResponse, PrimitiveError> {
        ensure_not_cancelled(ctx)?;
        let regex = if req.regex.unwrap_or(false) {
            Regex::new(&req.pattern).map_err(|error| {
                PrimitiveError::InvalidArgument(format!("invalid regex: {error}"))
            })?
        } else {
            Regex::new(&regex::escape(&req.pattern)).map_err(|error| {
                PrimitiveError::InvalidArgument(format!("invalid pattern: {error}"))
            })?
        };
        let glob = match &req.glob {
            Some(pattern) => Some(
                Glob::new(pattern)
                    .map_err(|error| {
                        PrimitiveError::InvalidArgument(format!("invalid glob: {error}"))
                    })?
                    .compile_matcher(),
            ),
            None => None,
        };
        let path_raw = req.path.unwrap_or_else(|| ".".into());
        let (root, _lexical, target) =
            resolve_read_path_with_lexical(&ctx.effective_project_root, &path_raw)?;
        let max_matches = req
            .max_matches
            .unwrap_or(self.limits.fs_search_default_matches)
            .min(self.limits.fs_search_hard_matches);
        let context_lines = req.context_lines.unwrap_or(0);
        let mut files: Vec<PathBuf> = Vec::new();
        if target.is_file() {
            files.push(target.clone());
        } else if target.is_dir() {
            let walker = WalkDir::new(&target)
                .follow_links(false)
                .into_iter()
                .filter_entry(|entry| entry.file_name() != ".git");
            for entry in walker {
                ensure_not_cancelled(ctx)?;
                let Ok(entry) = entry else { continue };
                let file_type = entry.file_type();
                let is_file = if file_type.is_file() {
                    true
                } else if file_type.is_symlink() && symlink_stays_in_root(entry.path(), &root) {
                    fs::metadata(entry.path())
                        .map(|m| m.is_file())
                        .unwrap_or(false)
                } else {
                    false
                };
                if is_file {
                    files.push(entry.path().to_path_buf());
                }
            }
        } else {
            return Err(PrimitiveError::InvalidArgument(format!(
                "path `{path_raw}` is neither a file nor a directory"
            )));
        }
        files.sort();
        let mut matches = Vec::new();
        let mut truncated = false;
        'files: for file in files {
            ensure_not_cancelled(ctx)?;
            let rel = file.strip_prefix(&root).unwrap_or(&file).to_path_buf();
            let rel_str = forward_slash(&rel);
            if let Some(glob) = &glob
                && !glob.is_match(&rel_str)
            {
                continue;
            }
            let Some(bytes) = read_bounded_search_file(&file, self.limits.fs_read_hard_bytes)
            else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let lines: Vec<&str> = text.lines().collect();
            for (index, line) in lines.iter().enumerate() {
                ensure_not_cancelled(ctx)?;
                if !regex.is_match(line) {
                    continue;
                }
                if matches.len() >= max_matches {
                    truncated = true;
                    break 'files;
                }
                let start = index.saturating_sub(context_lines);
                let end = index
                    .saturating_add(context_lines)
                    .saturating_add(1)
                    .min(lines.len());
                matches.push(FsSearchMatch {
                    path: rel_str.clone(),
                    line: index + 1,
                    text: lines[start..end].join("\n"),
                });
            }
        }
        matches.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
        Ok(FsSearchResponse { matches, truncated })
    }
}

fn ensure_not_cancelled(ctx: &PrimitiveContext) -> Result<(), PrimitiveError> {
    if ctx.cancel.is_cancelled() {
        Err(PrimitiveError::Cancelled)
    } else {
        Ok(())
    }
}

fn symlink_stays_in_root(path: &Path, root: &Path) -> bool {
    match fs::canonicalize(path) {
        Ok(target) => target.starts_with(root),
        Err(_) => false,
    }
}

fn read_bounded_search_file(path: &Path, limit_bytes: usize) -> Option<Vec<u8>> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > limit_bytes as u64 {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let probe_bytes = BINARY_PROBE_BYTES.min(limit_bytes);
    let mut prefix = Vec::with_capacity((metadata.len() as usize).min(probe_bytes));
    file.by_ref()
        .take(probe_bytes as u64)
        .read_to_end(&mut prefix)
        .ok()?;
    if prefix.contains(&0) {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    bytes.extend_from_slice(&prefix);
    let remaining = limit_bytes.saturating_sub(bytes.len());
    if remaining > 0 {
        file.by_ref()
            .take(remaining as u64)
            .read_to_end(&mut bytes)
            .ok()?;
    }
    if bytes.len() > limit_bytes {
        return None;
    }
    Some(bytes)
}

fn mtime_ns(metadata: &fs::Metadata) -> i128 {
    metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos() as i128)
        .unwrap_or(0)
}

fn forward_slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn truncate_utf8(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_owned(), true)
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), PrimitiveError> {
    let parent = target.parent().ok_or_else(|| {
        PrimitiveError::InvalidArgument(format!("path `{}` has no parent", target.display()))
    })?;
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let sequence = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(
        ".{file_name}.tmp-{}-{sequence}",
        std::process::id()
    ));
    if let Err(error) = fs::write(&temp, bytes) {
        let _ = fs::remove_file(&temp);
        return Err(PrimitiveError::Io(format!(
            "write temp `{}`: {error}",
            temp.display()
        )));
    }
    if let Err(error) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(PrimitiveError::Io(format!(
            "rename `{}` -> `{}`: {error}",
            temp.display(),
            target.display()
        )));
    }
    Ok(())
}
