//! `SKILL.md` 文件系统级渐进式披露：发现、极简摘要解析与 `$skill` 触发词提取。

use crate::protocol::SkillSummary;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 技能摘要描述的最大字符数。
pub const SKILL_DESCRIPTION_MAX_CHARS: usize = 120;

/// 按覆盖优先级发现技能：项目私有 > 项目通用 > 用户全局；同名后者不覆盖前者。
pub fn discover_skills(project_root: &Path, home_dir: Option<&Path>) -> Vec<SkillSummary> {
    let mut by_name: BTreeMap<String, SkillSummary> = BTreeMap::new();
    if let Some(home) = home_dir {
        scan_skills_dir(&home.join(".xylitol").join("skills"), &mut by_name);
    }
    scan_skills_dir(&project_root.join(".agents").join("skills"), &mut by_name);
    scan_skills_dir(&project_root.join(".xylitol").join("skills"), &mut by_name);
    by_name.into_values().collect()
}

fn scan_skills_dir(dir: &Path, by_name: &mut BTreeMap<String, SkillSummary>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    for skill_dir in dirs {
        let Some(dir_name) = skill_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let skill_file = skill_dir.join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let Some(summary) = parse_skill_file(&skill_file, dir_name) else {
            continue;
        };
        by_name.insert(summary.name.clone(), summary);
    }
}

fn parse_skill_file(path: &Path, dir_name: &str) -> Option<SkillSummary> {
    let raw = fs::read_to_string(path).ok()?;
    let (name, description) = parse_frontmatter(&raw, dir_name);
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Some(SkillSummary {
        name,
        description: truncate_description(description),
        path: resolved.to_string_lossy().into_owned(),
    })
}

fn parse_frontmatter(raw: &str, dir_name: &str) -> (String, String) {
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut lines = raw.lines();
    if lines.next().map(str::trim) == Some("---") {
        let mut lines = lines.peekable();
        while let Some(line) = lines.next() {
            let trimmed = line.trim();
            if trimmed == "---" {
                break;
            }
            if let Some(value) = trimmed.strip_prefix("name:") {
                let value = unquote(value.trim());
                if !value.is_empty() {
                    name = Some(value);
                }
            } else if let Some(value) = trimmed.strip_prefix("description:") {
                let value = value.trim();
                // ~keep 折叠/字面块标量（>- / | 等）需消费缩进续行，否则技能摘要只剩指示符文本。
                if value.starts_with('>') || value.starts_with('|') {
                    let mut parts: Vec<String> = Vec::new();
                    while let Some(next) = lines.peek() {
                        let indented = next.chars().next().is_some_and(char::is_whitespace);
                        if !next.is_empty() && !indented {
                            break;
                        }
                        let content = next.trim();
                        if !content.is_empty() {
                            parts.push(content.to_owned());
                        }
                        lines.next();
                    }
                    description = Some(parts.join(" "));
                } else {
                    description = Some(unquote(value));
                }
            }
        }
    }
    let name = name
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| dir_name.to_owned());
    (name, description.unwrap_or_default())
}

fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        return value[1..value.len() - 1].to_owned();
    }
    value.to_owned()
}

/// 将描述压成单行并硬截断到 `SKILL_DESCRIPTION_MAX_CHARS` 字符。
pub fn truncate_description(description: String) -> String {
    let single_line = description.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= SKILL_DESCRIPTION_MAX_CHARS {
        return single_line;
    }
    single_line
        .chars()
        .take(SKILL_DESCRIPTION_MAX_CHARS)
        .collect()
}

/// 从用户输入提取 `$skill-name` 触发词；遵循 `(?<![A-Za-z0-9_-])\$([a-zA-Z0-9][a-zA-Z0-9_-]*)`。
pub fn parse_skill_triggers(user_input: &str) -> Vec<String> {
    let bytes = user_input.as_bytes();
    let mut triggers = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        if i > 0 && is_skill_name_byte(bytes[i - 1]) {
            i += 1;
            continue;
        }
        let start = i + 1;
        if start >= bytes.len() || !is_alnum(bytes[start]) {
            i += 1;
            continue;
        }
        let mut end = start + 1;
        while end < bytes.len() && is_skill_name_byte(bytes[end]) {
            end += 1;
        }
        if let Ok(name) = std::str::from_utf8(&bytes[start..end]) {
            let name = name.to_owned();
            if !triggers.contains(&name) {
                triggers.push(name);
            }
        }
        i = end;
    }
    triggers
}

fn is_alnum(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
}

fn is_skill_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_parser_respects_boundaries() {
        assert_eq!(
            parse_skill_triggers("use $alpha and $beta-2, not x$gamma or $1bad"),
            vec!["alpha".to_owned(), "beta-2".to_owned(), "1bad".to_owned()]
        );
        assert!(parse_skill_triggers("no triggers here").is_empty());
    }

    #[test]
    fn frontmatter_block_scalar_description_is_folded() {
        let raw = "---\nname: demo\ndescription: >-\n  第一行技能说明\n  第二行继续\n---\n正文";
        let (name, description) = parse_frontmatter(raw, "fallback");
        assert_eq!(name, "demo");
        assert_eq!(description, "第一行技能说明 第二行继续");
    }

    #[test]
    fn frontmatter_literal_block_scalar_description_is_trimmed() {
        let raw = "---\nname: demo\ndescription: |\n  第一行\n  第二行\n---\n正文";
        let (_, description) = parse_frontmatter(raw, "fallback");
        assert_eq!(description, "第一行 第二行");
    }
}
