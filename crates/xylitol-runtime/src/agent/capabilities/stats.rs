use xylitol_plugin_sdk::XySessionStore;
use xylitol_plugin_sdk::error::XyError;

#[derive(Debug, Clone)]
pub struct SessionStats {
    pub session_id: String,
    pub user_messages: usize,
    pub assistant_messages: usize,
    pub total_messages: usize,
    pub thinking_level: String,
    pub model: Option<(String, String)>,
}

pub async fn compute(
    store: &dyn XySessionStore,
    session_id: &str,
) -> Result<SessionStats, XyError> {
    let ctx = store
        .build_session_context(session_id)
        .await
        .map_err(XyError::from)?;
    let user_messages = ctx
        .messages
        .iter()
        .filter(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
        .count();
    let assistant_messages = ctx
        .messages
        .iter()
        .filter(|m| m.get("role").and_then(|r| r.as_str()) == Some("assistant"))
        .count();
    let total_messages = ctx.messages.len();

    Ok(SessionStats {
        session_id: session_id.to_string(),
        user_messages,
        assistant_messages,
        total_messages,
        thinking_level: ctx.thinking_level,
        model: ctx.model,
    })
}
