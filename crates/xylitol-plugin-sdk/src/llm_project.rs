use std::collections::HashSet;

use crate::message::{AgentMessage, AgentPart, EnvLlmProjection, XyLlmMessage, now_ms};

pub fn fold_bash_for_llm(command: &str, output: &str) -> String {
    format!("$ {command}\n{output}")
}

pub fn fold_context_summary_for_llm(summary: &str) -> String {
    format!("[Context summary: {summary}]")
}

pub fn project_for_llm(messages: &[AgentMessage]) -> Vec<XyLlmMessage> {
    let mut out = Vec::with_capacity(messages.len());
    let mut live_tool_calls: HashSet<String> = HashSet::new();
    for msg in messages {
        match msg {
            AgentMessage::Llm(m) => {
                if m.is_error() {
                    live_tool_calls.clear();
                    continue;
                }
                match m {
                    XyLlmMessage::UserMessage { .. } => live_tool_calls.clear(),
                    XyLlmMessage::AssistantMessage { content, .. } => {
                        live_tool_calls.clear();
                        for part in content {
                            if let AgentPart::ToolCall { id, .. } = part {
                                live_tool_calls.insert(id.clone());
                            }
                        }
                    }
                    XyLlmMessage::ToolResultMessage { tool_use_id, .. } => {
                        if !live_tool_calls.remove(tool_use_id) {
                            continue;
                        }
                    }
                }
                out.push(m.clone());
            }
            AgentMessage::Env(env) => match env.llm_projection() {
                Some(EnvLlmProjection::Bash { command, output }) => {
                    out.push(user_text(fold_bash_for_llm(&command, &output)));
                }
                Some(EnvLlmProjection::ContextSummary { summary }) => {
                    out.push(user_text(fold_context_summary_for_llm(&summary)));
                }
                Some(EnvLlmProjection::CustomText { text }) => out.push(user_text(text)),
                None => {}
            },
        }
    }
    out
}

pub fn user_text(text: String) -> XyLlmMessage {
    XyLlmMessage::UserMessage {
        content: vec![AgentPart::text(text)],
        timestamp: now_ms(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::XyStopReason;

    fn assistant(stop_reason: XyStopReason, tool_id: Option<&str>) -> AgentMessage {
        let content = tool_id
            .map(|id| {
                vec![AgentPart::ToolCall {
                    id: id.into(),
                    name: "read".into(),
                    arguments: serde_json::json!({}),
                }]
            })
            .unwrap_or_default();
        AgentMessage::Llm(XyLlmMessage::AssistantMessage {
            content,
            stop_reason: Some(stop_reason),
            usage: None,
            api: String::new(),
            provider: "test".into(),
            model: "test".into(),
            response_id: None,
            error_message: None,
            timestamp: 0,
            diagnostics: Vec::new(),
        })
    }

    fn tool_result(id: &str) -> AgentMessage {
        AgentMessage::Llm(XyLlmMessage::ToolResultMessage {
            tool_use_id: id.into(),
            tool_name: "read".into(),
            content: vec![AgentPart::text("ok")],
            details: None,
            is_error: false,
            timestamp: 0,
        })
    }

    #[test]
    fn drops_tool_result_after_error_assistant() {
        let messages = vec![
            assistant(XyStopReason::Error, Some("t1")),
            tool_result("t1"),
        ];
        assert!(
            project_for_llm(&messages).is_empty(),
            "error assistant and its tool result must both be dropped"
        );
    }

    #[test]
    fn keeps_tool_result_for_live_tool_call() {
        let messages = vec![assistant(XyStopReason::Stop, Some("t1")), tool_result("t1")];
        let projected = project_for_llm(&messages);
        assert_eq!(projected.len(), 2);
        assert!(matches!(
            projected[1],
            XyLlmMessage::ToolResultMessage { .. }
        ));
    }

    #[test]
    fn drops_tool_result_without_call() {
        assert!(project_for_llm(&[tool_result("t1")]).is_empty());
    }
}
