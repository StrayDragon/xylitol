use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::TodoList;

fn default_error_kind() -> String {
    "Message".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEndReason {
    UserCancel,
    ModelError,
    MiddlewareStop,
    MiddlewareFault,
    ModalityUnsupported,
    StepLimit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub id: String,
    pub kind: String,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    AgentStart {
        session_id: String,
        model: String,
    },
    AgentEnd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<AgentEndReason>,
    },
    StepStart {
        step_index: u32,
    },
    StepEnd {
        step_index: u32,
    },
    MessageStart {
        role: String,
        #[serde(default)]
        message: Option<Value>,
    },
    MessageEnd {
        role: String,
        #[serde(default)]
        message: Option<Value>,
    },
    MessageUpdate {
        #[serde(default)]
        message: Option<Value>,
    },
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    ToolExecutionStart {
        id: String,
        name: String,
        args: Value,
    },
    ToolExecutionUpdate {
        id: String,
        output: String,
    },
    ToolExecutionEnd {
        id: String,
        name: String,
        result: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<serde_json::Value>,
        is_error: bool,
    },
    CompactionStart {
        reason: String,
    },
    CompactionEnd {
        #[serde(default)]
        result: Option<String>,
        #[serde(default)]
        aborted: bool,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        will_retry: bool,
        #[serde(default)]
        error_message: Option<String>,
        #[serde(default)]
        summary: Option<String>,
        #[serde(default)]
        tokens_before: Option<u64>,
        #[serde(default)]
        tokens_after: Option<u64>,
        #[serde(default)]
        notice: Option<String>,
    },
    ContextTokenSettlement {
        tokens: u64,
        provenance: String,
        usage_tokens: u64,
        trailing_tokens: u64,
        #[serde(default)]
        last_usage_index: Option<usize>,
        #[serde(default)]
        prompt_cache: String,
        #[serde(default)]
        prompt_cache_tokens: Option<u64>,
        reason: String,
    },
    ModelSelect {
        provider: String,
        model_id: String,
    },
    ThinkingLevelChanged {
        level: String,
    },
    QueueUpdate {
        #[serde(default)]
        items: Vec<QueueItem>,
    },
    TodoUpdated {
        list: TodoList,
    },
    // @llmanspec:req:r3370#信封往返推进
    WorkflowUpdated {
        workflow: Value,
    },
    AutoRetryStart {
        attempt: u32,
        max_retries: u32,
        delay_ms: u64,
    },
    AutoRetryEnd {
        success: bool,
        attempt: u32,
    },
    Error {
        #[serde(default = "default_error_kind")]
        kind: String,
        message: String,
    },
    SessionInfoChanged {
        key: String,
        value: Value,
    },
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_execution_tags_are_snake_case() {
        let ev = Event::ToolExecutionStart {
            id: "t1".into(),
            name: "read".into(),
            args: serde_json::json!({"path": "a.rs"}),
        };
        let v = serde_json::to_value(&ev).expect("json");
        assert_eq!(v["type"], "tool_execution_start");
        let back: Event = serde_json::from_value(v).expect("round trip");
        assert_eq!(back, ev);
    }

    #[test]
    fn unknown_type_degrades_to_unknown() {
        let ev: Event = serde_json::from_str(r#"{"type":"future_variant","x":1}"#).expect("ok");
        assert_eq!(ev, Event::Unknown);
    }

    #[test]
    fn error_kind_defaults_when_absent() {
        let ev: Event = serde_json::from_str(r#"{"type":"error","message":"boom"}"#).expect("ok");
        assert_eq!(
            ev,
            Event::Error {
                kind: "Message".into(),
                message: "boom".into()
            }
        );
    }

    #[test]
    fn tool_end_requires_is_error() {
        let missing = r#"{"type":"tool_execution_end","id":"t","name":"n","result":"r"}"#;
        assert!(serde_json::from_str::<Event>(missing).is_err());
    }

    #[test]
    fn every_variant_round_trips_through_json() {
        let samples = vec![
            Event::AgentStart {
                session_id: "s".into(),
                model: "m".into(),
            },
            Event::AgentEnd { reason: None },
            Event::StepStart { step_index: 1 },
            Event::StepEnd { step_index: 1 },
            Event::MessageStart {
                role: "assistant".into(),
                message: None,
            },
            Event::MessageEnd {
                role: "assistant".into(),
                message: Some(serde_json::json!({"k": 1})),
            },
            Event::MessageUpdate { message: None },
            Event::TextDelta { text: "d".into() },
            Event::ThinkingDelta { text: "d".into() },
            Event::ToolExecutionStart {
                id: "t1".into(),
                name: "read".into(),
                args: serde_json::json!({}),
            },
            Event::ToolExecutionUpdate {
                id: "t1".into(),
                output: "o".into(),
            },
            Event::ToolExecutionEnd {
                id: "t1".into(),
                name: "read".into(),
                result: "r".into(),
                details: None,
                is_error: false,
            },
            Event::CompactionStart {
                reason: "auto".into(),
            },
            Event::CompactionEnd {
                result: None,
                aborted: true,
                reason: "r".into(),
                will_retry: false,
                error_message: None,
                summary: Some("s".into()),
                tokens_before: Some(10),
                tokens_after: Some(5),
                notice: None,
            },
            Event::ContextTokenSettlement {
                tokens: 1,
                provenance: "p".into(),
                usage_tokens: 2,
                trailing_tokens: 3,
                last_usage_index: Some(4),
                prompt_cache: "hit".into(),
                prompt_cache_tokens: Some(2),
                reason: "r".into(),
            },
            Event::ModelSelect {
                provider: "p".into(),
                model_id: "m".into(),
            },
            Event::ThinkingLevelChanged {
                level: "high".into(),
            },
            Event::QueueUpdate {
                items: vec![QueueItem {
                    id: "q1".into(),
                    kind: "steer".into(),
                    preview: "hi".into(),
                }],
            },
            Event::TodoUpdated {
                list: TodoList::default(),
            },
            Event::AutoRetryStart {
                attempt: 1,
                max_retries: 3,
                delay_ms: 100,
            },
            Event::AutoRetryEnd {
                success: true,
                attempt: 1,
            },
            Event::Error {
                kind: "Message".into(),
                message: "boom".into(),
            },
            Event::SessionInfoChanged {
                key: "k".into(),
                value: serde_json::json!(1),
            },
            Event::Unknown,
        ];
        for ev in samples {
            let wire = serde_json::to_value(&ev).expect("serialize");
            let back: Event = serde_json::from_value(wire.clone()).expect("deserialize");
            assert_eq!(back, ev, "round trip of {wire}");
        }
    }
}
