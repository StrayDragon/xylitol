use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use async_trait::async_trait;
use xylitol_plugin_sdk::message::{AgentMessage, AgentPart, XyLlmMessage};
use xylitol_plugin_sdk::session::SessionEntry;

use crate::config::{DedupMode, InjectorPoint, Placement};
use crate::registry::{InjectorContext, NativeInjector};

pub struct WorkspaceContextInjector {
    id: String,
    tools: Vec<String>,
    seen: Mutex<HashMap<String, BTreeMap<PathBuf, String>>>,
}

impl WorkspaceContextInjector {
    pub fn new(id: impl Into<String>, tools: Vec<String>) -> Self {
        Self {
            id: id.into(),
            tools,
            seen: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl NativeInjector for WorkspaceContextInjector {
    fn id(&self) -> &str {
        &self.id
    }

    fn point(&self) -> InjectorPoint {
        InjectorPoint::StepStart
    }

    fn placement(&self) -> Placement {
        Placement::Ephemeral
    }

    fn dedup(&self) -> DedupMode {
        DedupMode::None
    }

    fn group(&self) -> Option<&str> {
        Some("system-reminder")
    }

    async fn produce(&self, ctx: &InjectorContext<'_>) -> Option<String> {
        let session_id = ctx.session_id?;
        let store = ctx.store?;
        let workspaces = &ctx.before.workspaces;
        if workspaces.len() <= 1 {
            return None;
        }
        let additional: Vec<PathBuf> = workspaces[1..].iter().map(PathBuf::from).collect();
        let primary = PathBuf::from(&workspaces[0]);
        let entries = match store.load_leaf_branch(session_id).await {
            Ok(entries) => entries,
            Err(e) => {
                log::warn!(
                    target: "xylitol::context_inject",
                    "workspace context store load failed session={session_id}: {e}"
                );
                return None;
            }
        };
        let touched = touched_files(&entries, &primary, &additional, &self.tools);
        let current = collect_agents_files(&touched, &additional);
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = seen.get(session_id).cloned().unwrap_or_default();
        let lines = render_context(&previous, &current);
        if seen.len() > 128 && !seen.contains_key(session_id) {
            seen.clear();
        }
        seen.insert(session_id.to_string(), current);
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n\n"))
        }
    }
}

fn render_context(
    previous: &BTreeMap<PathBuf, String>,
    current: &BTreeMap<PathBuf, String>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (path, content) in current {
        lines.push(format!("## {}\n{}", path.display(), content));
    }
    for path in previous.keys() {
        if !current.contains_key(path) {
            lines.push(format!("(removed) {}", path.display()));
        }
    }
    lines
}

fn touched_files(
    entries: &[SessionEntry],
    primary: &Path,
    additional: &[PathBuf],
    tools: &[String],
) -> Vec<(PathBuf, PathBuf)> {
    let successful = successful_tool_calls(entries);
    let mut touched = Vec::new();
    for entry in entries {
        let SessionEntry::Message(message) = entry else {
            continue;
        };
        let Ok(AgentMessage::Llm(XyLlmMessage::AssistantMessage { content, .. })) =
            serde_json::from_value::<AgentMessage>(message.message.clone())
        else {
            continue;
        };
        for part in content {
            let AgentPart::ToolCall {
                id,
                name,
                arguments,
                ..
            } = part
            else {
                continue;
            };
            if !tools.iter().any(|tool| tool == &name) || !successful.contains(&id) {
                continue;
            }
            let Some(raw) = arguments.get("path").and_then(|value| value.as_str()) else {
                continue;
            };
            let canonical = match resolve_path(Path::new(raw), primary) {
                Some(path) => path,
                None => continue,
            };
            if let Some(root) = workspace_for(&canonical, additional) {
                if primary.starts_with(&root) && canonical.starts_with(primary) {
                    continue;
                }
                if !touched.iter().any(|(path, _)| path == &canonical) {
                    touched.push((canonical, root));
                }
            }
        }
    }
    touched
}

fn successful_tool_calls(entries: &[SessionEntry]) -> HashSet<String> {
    let mut out = HashSet::new();
    for entry in entries {
        let SessionEntry::Message(message) = entry else {
            continue;
        };
        let Ok(AgentMessage::Llm(XyLlmMessage::ToolResultMessage {
            tool_use_id,
            is_error,
            ..
        })) = serde_json::from_value::<AgentMessage>(message.message.clone())
        else {
            continue;
        };
        if !is_error {
            out.insert(tool_use_id);
        }
    }
    out
}

fn resolve_path(path: &Path, primary: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        primary.join(path)
    };
    if let Ok(canonical) = absolute.canonicalize() {
        return Some(canonical);
    }
    let parent = absolute.parent()?.canonicalize().ok()?;
    let name = absolute.file_name()?;
    Some(parent.join(name))
}

fn workspace_for(path: &Path, additional: &[PathBuf]) -> Option<PathBuf> {
    additional
        .iter()
        .filter(|root| path.starts_with(root) && path != root.as_path())
        .max_by_key(|root| root.components().count())
        .cloned()
}

fn collect_agents_files(
    touched: &[(PathBuf, PathBuf)],
    roots: &[PathBuf],
) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for (file, root) in touched {
        let mut dir = file.parent();
        while let Some(current) = dir {
            if current == root || roots.iter().any(|candidate| candidate == current) {
                break;
            }
            for name in ["AGENTS.md", "CLAUDE.md"] {
                let path = current.join(name);
                if path.is_file() {
                    match std::fs::read_to_string(&path) {
                        Ok(content) => {
                            let content = content.trim().to_string();
                            if !content.is_empty() {
                                out.insert(path, content);
                            }
                        }
                        Err(e) => log::warn!(
                            target: "xylitol::context_inject",
                            "workspace context read failed path={}: {e}",
                            path.display()
                        ),
                    }
                    break;
                }
            }
            dir = current.parent();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use xylitol_plugin_sdk::session::{EntryBase, MessageEntry};

    fn message_entry(id: &str, name: &str, path: &str) -> SessionEntry {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "e".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: serde_json::json!({
                "role": "assistant",
                "content": [{
                    "type": "toolCall",
                    "id": id,
                    "name": name,
                    "arguments": { "path": path }
                }],
                "api": "",
                "provider": "",
                "model": ""
            }),
        })
    }

    fn tool_result_entry(id: &str, is_error: bool) -> SessionEntry {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: format!("result-{id}"),
                parent_id: None,
                timestamp: 0,
            },
            message: serde_json::json!({
                "role": "toolResult",
                "toolCallId": id,
                "toolName": "read",
                "content": [],
                "isError": is_error
            }),
        })
    }

    #[test]
    fn workspace_for_skips_root_itself() {
        let root = PathBuf::from("/ws");
        assert!(workspace_for(Path::new("/ws"), std::slice::from_ref(&root)).is_none());
        assert_eq!(
            workspace_for(Path::new("/ws/sub/file.rs"), std::slice::from_ref(&root)),
            Some(root)
        );
        assert!(workspace_for(Path::new("/other/file.rs"), &[PathBuf::from("/ws")]).is_none());
    }

    #[test]
    fn collect_agents_files_stops_at_workspace_root() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-ctx-{}", std::process::id()));
        let root = dir.join("ws");
        let nested = root.join("sub");
        let deep = nested.join("deep");
        std::fs::create_dir_all(&deep).expect("temp dirs");
        std::fs::write(nested.join("AGENTS.md"), "NESTED_RULE\n").expect("write nested");
        std::fs::write(dir.join("AGENTS.md"), "OUTSIDE_RULE\n").expect("write outside");
        let file = deep.join("file.rs");
        let files = collect_agents_files(&[(file, root.clone())], std::slice::from_ref(&root));
        assert!(files.keys().any(|path| path.ends_with("sub/AGENTS.md")));
        assert!(!files.keys().any(|path| path.ends_with("ws/AGENTS.md")));
        assert!(
            files
                .values()
                .any(|content| content.contains("NESTED_RULE"))
        );
        assert!(
            !files
                .values()
                .any(|content| content.contains("OUTSIDE_RULE"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touched_files_resolves_relative_and_new_files() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-touch-{}", std::process::id()));
        let raw_root = dir.join("ws");
        let raw_primary = dir.join("primary");
        std::fs::create_dir_all(raw_root.join("sub")).expect("dirs");
        std::fs::create_dir_all(&raw_primary).expect("primary");
        let root = raw_root.canonicalize().expect("canonical root");
        let primary = raw_primary.canonicalize().expect("canonical primary");
        std::fs::write(root.join("sub/existing.rs"), "x").expect("file");
        let entries = vec![
            message_entry("r1", "read", root.join("sub/existing.rs").to_str().unwrap()),
            tool_result_entry("r1", false),
            message_entry("w1", "write", root.join("sub/new.rs").to_str().unwrap()),
            tool_result_entry("w1", false),
            message_entry("e1", "edit", "local.rs"),
            tool_result_entry("e1", true),
        ];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&root),
            &["read".into(), "write".into(), "edit".into()],
        );
        assert_eq!(touched.len(), 2);
        assert!(
            touched
                .iter()
                .any(|(path, _)| path.ends_with("sub/existing.rs"))
        );
        assert!(touched.iter().any(|(path, _)| path.ends_with("sub/new.rs")));
        assert!(!touched.iter().any(|(path, _)| path.ends_with("local.rs")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_context_repeats_current_and_reports_removal() {
        let mut previous = BTreeMap::new();
        previous.insert(PathBuf::from("/ws/a.md"), "old".to_string());
        previous.insert(PathBuf::from("/ws/b.md"), "gone".to_string());
        let mut current = BTreeMap::new();
        current.insert(PathBuf::from("/ws/a.md"), "new".to_string());
        let lines = render_context(&previous, &current);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("new") && !line.contains("old"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("(removed)") && line.contains("b.md"))
        );
        let repeated = render_context(&current, &current);
        assert!(repeated.iter().any(|line| line.contains("new")));
    }

    #[test]
    fn touched_files_accepts_nested_workspace_under_primary() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-nested-{}", std::process::id()));
        let primary = dir.join("repo");
        let nested = primary.join("pkg");
        std::fs::create_dir_all(nested.join("src")).expect("dirs");
        std::fs::write(nested.join("src/main.rs"), "x").expect("file");
        let primary = primary.canonicalize().expect("canonical primary");
        let nested = nested.canonicalize().expect("canonical nested");
        let entries = vec![
            message_entry("r1", "read", nested.join("src/main.rs").to_str().unwrap()),
            tool_result_entry("r1", false),
        ];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&nested),
            &["read".into()],
        );
        assert_eq!(touched.len(), 1);
        assert_eq!(touched[0].1, nested);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touched_files_skips_ancestor_workspace_under_primary() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-ancestor-{}", std::process::id()));
        let ancestor = dir.join("a");
        let primary = ancestor.join("b");
        std::fs::create_dir_all(primary.join("sub")).expect("dirs");
        std::fs::write(primary.join("sub/file.rs"), "x").expect("file");
        let ancestor = ancestor.canonicalize().expect("canonical ancestor");
        let primary = primary.canonicalize().expect("canonical primary");
        let entries = vec![
            message_entry("r1", "read", primary.join("sub/file.rs").to_str().unwrap()),
            tool_result_entry("r1", false),
        ];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&ancestor),
            &["read".into()],
        );
        assert!(touched.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touched_files_accepts_ancestor_workspace_outside_primary() {
        let dir =
            std::env::temp_dir().join(format!("xylitol-ws-ancestor-out-{}", std::process::id()));
        let ancestor = dir.join("a");
        let primary = ancestor.join("b");
        let other = ancestor.join("other");
        std::fs::create_dir_all(&primary).expect("primary dir");
        std::fs::create_dir_all(&other).expect("other dir");
        std::fs::write(other.join("file.rs"), "x").expect("file");
        let ancestor = ancestor.canonicalize().expect("canonical ancestor");
        let primary = primary.canonicalize().expect("canonical primary");
        let entries = vec![
            message_entry("r1", "read", other.join("file.rs").to_str().unwrap()),
            tool_result_entry("r1", false),
        ];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&ancestor),
            &["read".into()],
        );
        assert_eq!(touched.len(), 1);
        assert_eq!(touched[0].1, ancestor);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touched_files_ignores_failed_tool_calls() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-failed-{}", std::process::id()));
        let root = dir.join("ws");
        let primary = dir.join("primary");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::create_dir_all(&primary).expect("primary");
        std::fs::write(root.join("file.rs"), "x").expect("file");
        let root = root.canonicalize().expect("canonical root");
        let primary = primary.canonicalize().expect("canonical primary");
        let entries = vec![
            message_entry("r1", "read", root.join("file.rs").to_str().unwrap()),
            tool_result_entry("r1", true),
        ];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&root),
            &["read".into()],
        );
        assert!(touched.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn touched_files_ignores_calls_without_results() {
        let dir = std::env::temp_dir().join(format!("xylitol-ws-missing-{}", std::process::id()));
        let root = dir.join("ws");
        let primary = dir.join("primary");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::create_dir_all(&primary).expect("primary");
        std::fs::write(root.join("file.rs"), "x").expect("file");
        let root = root.canonicalize().expect("canonical root");
        let primary = primary.canonicalize().expect("canonical primary");
        let entries = vec![message_entry(
            "r1",
            "read",
            root.join("file.rs").to_str().unwrap(),
        )];
        let touched = touched_files(
            &entries,
            &primary,
            std::slice::from_ref(&root),
            &["read".into()],
        );
        assert!(touched.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
