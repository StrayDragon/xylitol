use std::sync::Arc;

use crate::driver::{XyDriver, XyDriverError};
use crate::session_resume::cwd_matches;
use xylitol_plugin_sdk::SessionListEntry;
use xylitol_plugin_sdk::XySessionStore;
use xylitol_plugin_sdk::error::XySessionStoreError;
use xylitol_plugin_sdk::session::{SessionEntry, message_role, message_text};

pub fn user_prompt_texts_from_entries(entries: &[SessionEntry]) -> Vec<String> {
    let mut out = Vec::new();
    for entry in entries {
        let SessionEntry::Message(m) = entry else {
            continue;
        };
        if message_role(&m.message) != Some("user") {
            continue;
        }
        let text = message_text(&m.message);
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with('/') {
            continue;
        }
        out.push(text);
    }
    out
}

async fn seed_texts_from_listed<F, Fut>(
    listed: Vec<SessionListEntry>,
    current_cwd: &str,
    current_id: Option<&str>,
    n: u32,
    mut load_entries: F,
) -> Vec<String>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Option<Vec<SessionEntry>>>,
{
    let mut matched: Vec<_> = listed
        .into_iter()
        .filter(|e| cwd_matches(e.cwd.as_deref(), current_cwd))
        .filter(|e| current_id.is_none_or(|id| e.id != id))
        .collect();
    matched.sort_by(|a, b| {
        b.modified_unix
            .unwrap_or(0)
            .cmp(&a.modified_unix.unwrap_or(0))
    });
    matched.truncate(n as usize);
    matched.reverse();
    let mut texts = Vec::new();
    for entry in matched {
        match load_entries(entry.id.clone()).await {
            Some(entries) => texts.extend(user_prompt_texts_from_entries(&entries)),
            None => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed skip session {}",
                    entry.id
                );
            }
        }
    }
    texts
}

pub async fn collect_new_session_seed_from_store(
    store: &dyn XySessionStore,
    current_cwd: &str,
    current_id: Option<&str>,
    n: u32,
) -> Vec<String> {
    if n == 0 {
        return Vec::new();
    }
    let listed = match store.list_sessions().await {
        Ok(listed) => listed,
        Err(error) => {
            log::warn!(
                target: "xylitol::tui",
                "editor history seed list sessions failed: {error}"
            );
            return Vec::new();
        }
    };
    seed_texts_from_listed(listed, current_cwd, current_id, n, |id| async move {
        match store.load_entries(&id).await {
            Ok(entries) => Some(entries),
            Err(e) => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed skip session {id}: {e}"
                );
                None
            }
        }
    })
    .await
}

pub async fn collect_new_session_seed(
    driver: &mut dyn XyDriver,
    current_cwd: &str,
    current_id: Option<&str>,
    n: u32,
) -> Result<Vec<String>, XyDriverError> {
    if let Some(store) = driver.session_store() {
        return Ok(
            collect_new_session_seed_from_store(store.as_ref(), current_cwd, current_id, n).await,
        );
    }
    if n == 0 {
        return Ok(Vec::new());
    }
    let listed =
        match crate::dispatch::dispatch(driver, xylitol_protocol::Command::ListSessions {}).await {
            Ok(crate::dispatch::DispatchOutcome::Sessions(sessions)) => sessions,
            Ok(other) => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed list sessions returned unexpected outcome: {other:?}"
                );
                Vec::new()
            }
            Err(error) => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed list sessions failed: {error}"
                );
                Vec::new()
            }
        };
    let mut matched: Vec<_> = listed
        .into_iter()
        .filter(|e| cwd_matches(e.cwd.as_deref(), current_cwd))
        .filter(|e| current_id.is_none_or(|id| e.id != id))
        .collect();
    matched.sort_by(|a, b| {
        b.modified_unix
            .unwrap_or(0)
            .cmp(&a.modified_unix.unwrap_or(0))
    });
    matched.truncate(n as usize);
    matched.reverse();
    let mut texts = Vec::new();
    for entry in matched {
        match crate::dispatch::dispatch(
            driver,
            xylitol_protocol::Command::LoadSessionEntries {
                session_id: entry.id.clone(),
            },
        )
        .await
        {
            Ok(crate::dispatch::DispatchOutcome::SessionEntries(entries)) => {
                texts.extend(user_prompt_texts_from_entries(&entries));
            }
            Ok(_) => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed skip session {}: unexpected outcome",
                    entry.id
                );
            }
            Err(e) => {
                log::warn!(
                    target: "xylitol::tui",
                    "editor history seed skip session {}: {e}",
                    entry.id
                );
            }
        }
    }
    Ok(texts)
}

pub fn spawn_new_session_seed(
    store: Arc<dyn XySessionStore>,
    current_cwd: String,
    current_id: Option<String>,
    n: u32,
) -> tokio::task::JoinHandle<Vec<String>> {
    tokio::spawn(async move {
        collect_new_session_seed_from_store(store.as_ref(), &current_cwd, current_id.as_deref(), n)
            .await
    })
}

pub fn spawn_cli_session_load(
    store: Arc<dyn XySessionStore>,
    session_id: String,
) -> tokio::task::JoinHandle<Result<Vec<SessionEntry>, XySessionStoreError>> {
    tokio::spawn(async move { store.load_entries(&session_id).await })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xylitol_plugin_sdk::session::{EntryBase, MessageEntry, fixture_message_json};

    fn msg(role: &str, text: &str) -> SessionEntry {
        SessionEntry::Message(MessageEntry {
            base: EntryBase {
                entry_type: "message".into(),
                id: "e".into(),
                parent_id: None,
                timestamp: 0,
            },
            message: fixture_message_json(role, text),
        })
    }

    #[test]
    fn extracts_user_skips_slash_and_assistant() {
        let entries = vec![
            msg("user", "hello"),
            msg("assistant", "hi"),
            msg("user", "/session-name x"),
            msg("user", "  /model "),
            msg("user", "world"),
        ];
        assert_eq!(
            user_prompt_texts_from_entries(&entries),
            vec!["hello".to_string(), "world".to_string()]
        );
    }

    #[tokio::test]
    async fn collect_seed_from_store_skips_other_cwd() {
        use crate::debug_fixtures::InMemorySessionStore;
        use std::sync::Arc;
        use xylitol_plugin_sdk::XySessionStore;

        let store: Arc<dyn XySessionStore> = Arc::new(InMemorySessionStore::new());

        let here = format!("here-{}", uuid::Uuid::new_v4());
        let other = format!("other-{}", uuid::Uuid::new_v4());
        store.create(&here, Some("/proj-a"), None).await.unwrap();
        store
            .append_session_entry(
                &here,
                &SessionEntry::Message(MessageEntry {
                    base: EntryBase {
                        entry_type: "message".into(),
                        id: "u1".into(),
                        parent_id: None,
                        timestamp: 0,
                    },
                    message: fixture_message_json("user", "seed me"),
                }),
            )
            .await
            .unwrap();
        store.create(&other, Some("/proj-b"), None).await.unwrap();
        store
            .append_session_entry(
                &other,
                &SessionEntry::Message(MessageEntry {
                    base: EntryBase {
                        entry_type: "message".into(),
                        id: "u2".into(),
                        parent_id: None,
                        timestamp: 0,
                    },
                    message: fixture_message_json("user", "wrong cwd"),
                }),
            )
            .await
            .unwrap();

        let texts = collect_new_session_seed_from_store(store.as_ref(), "/proj-a", None, 3).await;
        assert!(
            texts.iter().any(|t| t == "seed me"),
            "same-cwd prompts: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == "wrong cwd"),
            "other cwd must not seed: {texts:?}"
        );
    }

    #[tokio::test]
    async fn spawn_cli_session_load_returns_entries() {
        use crate::debug_fixtures::InMemorySessionStore;
        use std::sync::Arc;
        use xylitol_plugin_sdk::XySessionStore;

        let store: Arc<dyn XySessionStore> = Arc::new(InMemorySessionStore::new());
        let sid = format!("cli-{}", uuid::Uuid::new_v4());
        store.create(&sid, Some("."), None).await.unwrap();
        store
            .append_session_entry(
                &sid,
                &SessionEntry::Message(MessageEntry {
                    base: EntryBase {
                        entry_type: "message".into(),
                        id: "u1".into(),
                        parent_id: None,
                        timestamp: 0,
                    },
                    message: fixture_message_json("user", "restored"),
                }),
            )
            .await
            .unwrap();

        let entries = spawn_cli_session_load(store, sid).await.unwrap().unwrap();
        assert!(
            user_prompt_texts_from_entries(&entries)
                .iter()
                .any(|t| t == "restored")
        );
    }
}
