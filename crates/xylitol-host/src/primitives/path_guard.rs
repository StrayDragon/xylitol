//! 路径锚定守卫：所有文件读写都严格限定在 `ctx.effective_project_root` 内。

use super::PrimitiveError;
use std::path::{Component, Path, PathBuf};

/// 经路径守卫解析后的路径三元组：规范根、词法路径、相对根路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedPath {
    pub root: PathBuf,
    pub lexical: PathBuf,
    pub relative: PathBuf,
    pub resolved: PathBuf,
}

fn canonical_root(root: &Path) -> Result<PathBuf, PrimitiveError> {
    std::fs::canonicalize(root).map_err(|error| {
        PrimitiveError::Io(format!(
            "project root `{}` is unavailable: {error}",
            root.display()
        ))
    })
}

/// 去除 `.` 并归约内部 `..`；任何越出根的引用直接返回 `PATH_OUTSIDE_PROJECT_ROOT`。
pub fn normalize_relative(root: &Path, raw: &str) -> Result<(PathBuf, PathBuf), PrimitiveError> {
    if raw.contains('\0') {
        return Err(PrimitiveError::PathOutsideProjectRoot(
            "path contains a NUL byte".into(),
        ));
    }
    if raw.is_empty() {
        return Err(PrimitiveError::InvalidArgument(
            "path must not be empty".into(),
        ));
    }
    let root_canon = canonical_root(root)?;
    let raw_path = Path::new(raw);
    let relative_input = if raw_path.is_absolute() {
        raw_path
            .strip_prefix(root)
            .or_else(|_| raw_path.strip_prefix(&root_canon))
            .map_err(|_| {
                PrimitiveError::PathOutsideProjectRoot(format!(
                    "absolute path `{raw}` is outside the project root"
                ))
            })?
            .to_path_buf()
    } else {
        raw_path.to_path_buf()
    };
    let mut normalized = PathBuf::new();
    for component in relative_input.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(PrimitiveError::PathOutsideProjectRoot(format!(
                        "path `{raw}` escapes the project root"
                    )));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(PrimitiveError::PathOutsideProjectRoot(format!(
                    "path `{raw}` is outside the project root"
                )));
            }
        }
    }
    Ok((root_canon, normalized))
}

/// 返回词法路径与相对路径；不要求目标存在，但拒绝任何越根引用。
pub fn lexical_path(root: &Path, raw: &str) -> Result<(PathBuf, PathBuf, PathBuf), PrimitiveError> {
    let (root_canon, relative) = normalize_relative(root, raw)?;
    let lexical = root_canon.join(&relative);
    Ok((root_canon, lexical, relative))
}

/// 沿父链找到最长已存在祖先并校验其规范路径在根内，随后拼回未创建的后代分段。
pub fn resolve_existing_ancestor(root: &Path, raw: &str) -> Result<GuardedPath, PrimitiveError> {
    let (root_canon, lexical, relative) = lexical_path(root, raw)?;
    let mut ancestor = lexical.as_path();
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                let canonical = std::fs::canonicalize(ancestor).map_err(|error| {
                    if metadata.file_type().is_symlink() {
                        PrimitiveError::PathOutsideProjectRoot(format!(
                            "path `{raw}` traverses an unresolvable symlink: {error}"
                        ))
                    } else {
                        PrimitiveError::Io(format!(
                            "failed to resolve `{}`: {error}",
                            ancestor.display()
                        ))
                    }
                })?;
                if !canonical.starts_with(&root_canon) {
                    return Err(PrimitiveError::PathOutsideProjectRoot(format!(
                        "path `{raw}` resolves outside the project root"
                    )));
                }
                let suffix = lexical
                    .strip_prefix(ancestor)
                    .unwrap_or_else(|_| Path::new(""));
                let resolved = if suffix.as_os_str().is_empty() {
                    canonical
                } else {
                    canonical.join(suffix)
                };
                if !resolved.starts_with(&root_canon) {
                    return Err(PrimitiveError::PathOutsideProjectRoot(format!(
                        "path `{raw}` resolves outside the project root"
                    )));
                }
                return Ok(GuardedPath {
                    root: root_canon,
                    lexical,
                    relative,
                    resolved,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => match ancestor.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => ancestor = parent,
                _ => {
                    return Err(PrimitiveError::PathOutsideProjectRoot(format!(
                        "path `{raw}` has no ancestor inside the project root"
                    )));
                }
            },
            Err(error) => {
                return Err(PrimitiveError::Io(format!(
                    "failed to inspect `{}`: {error}",
                    ancestor.display()
                )));
            }
        }
    }
}

/// 校验读取路径存在且解析后仍在根内，返回 `(规范根, 词法路径, 规范路径)`。
pub fn resolve_read_path_with_lexical(
    root: &Path,
    raw: &str,
) -> Result<(PathBuf, PathBuf, PathBuf), PrimitiveError> {
    let guarded = resolve_existing_ancestor(root, raw)?;
    let canonical = std::fs::canonicalize(&guarded.lexical).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            PrimitiveError::NotFound(format!("path `{raw}` does not exist"))
        } else {
            PrimitiveError::Io(format!("failed to resolve path `{raw}`: {error}"))
        }
    })?;
    if !canonical.starts_with(&guarded.root) {
        return Err(PrimitiveError::PathOutsideProjectRoot(format!(
            "path `{raw}` resolves outside the project root"
        )));
    }
    Ok((guarded.root, guarded.lexical, canonical))
}

/// 校验读取路径并返回其规范绝对路径。
pub fn resolve_read_path(root: &Path, raw: &str) -> Result<PathBuf, PrimitiveError> {
    let (_, _, canonical) = resolve_read_path_with_lexical(root, raw)?;
    Ok(canonical)
}

/// 校验写入目标：最长已存在祖先在根内、禁止外部 symlink、拒绝把根自身当文件写。
pub fn resolve_write_path(root: &Path, raw: &str) -> Result<PathBuf, PrimitiveError> {
    let guarded = resolve_existing_ancestor(root, raw)?;
    if guarded.relative.as_os_str().is_empty() {
        return Err(PrimitiveError::InvalidArgument(
            "write path must name a file".into(),
        ));
    }
    Ok(guarded.resolved)
}
