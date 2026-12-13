use serde::Serialize;
use serde_json::Value;

use xylitol_plugin_sdk::session::TodoList as DomainTodoList;
use xylitol_plugin_sdk::{
    AgentEndReason, AgentMessage, CompactionOutcome, ContextTokenEstimate, PromptCacheRead,
    TokenProvenance, XyEvent, XyEventError,
};
use xylitol_protocol::{AgentEndReason as WireAgentEndReason, Event, TodoList as WireTodoList};

#[derive(Debug, thiserror::Error)]
pub enum WireEventError {
    #[error("wire event payload is not JSON-representable: {0}")]
    Payload(#[from] serde_json::Error),
    #[error("unknown wire event variant")]
    Unknown,
}

fn queue_item_to_wire(
    item: &xylitol_plugin_sdk::session::QueueItem,
) -> xylitol_protocol::QueueItem {
    xylitol_protocol::QueueItem {
        id: item.id.clone(),
        kind: item.kind.as_str().to_string(),
        preview: item.preview.clone(),
    }
}

fn queue_item_from_wire(
    item: &xylitol_protocol::QueueItem,
) -> xylitol_plugin_sdk::session::QueueItem {
    xylitol_plugin_sdk::session::QueueItem {
        id: item.id.clone(),
        kind: xylitol_plugin_sdk::session::QueueItemKind::from_wire(&item.kind),
        preview: item.preview.clone(),
    }
}

// @llmanspec:req:r3370#信封往返推进
pub fn event_to_wire(event: &XyEvent) -> Result<Event, WireEventError> {
    match event {
        XyEvent::AgentStart { session_id, model } => Ok(Event::AgentStart {
            session_id: session_id.clone(),
            model: model.clone(),
        }),
        XyEvent::AgentEnd { reason, .. } => Ok(Event::AgentEnd {
            reason: reason.map(agent_end_reason_to_wire),
        }),
        XyEvent::StepStart { step_index } => Ok(Event::StepStart {
            step_index: *step_index,
        }),
        XyEvent::StepEnd { step_index } => Ok(Event::StepEnd {
            step_index: *step_index,
        }),
        XyEvent::MessageStart { role, message } => message_start_to_wire(role, message),
        XyEvent::MessageUpdate { message } => message_update_to_wire(message),
        XyEvent::MessageEnd { role, message } => message_end_to_wire(role, message),
        XyEvent::TextDelta(text) => Ok(Event::TextDelta { text: text.clone() }),
        XyEvent::ThinkingDelta(text) => Ok(Event::ThinkingDelta { text: text.clone() }),
        XyEvent::ToolExecutionStart { id, name, args } => Ok(Event::ToolExecutionStart {
            id: id.clone(),
            name: name.clone(),
            args: args.clone(),
        }),
        XyEvent::ToolExecutionUpdate { id, output } => Ok(Event::ToolExecutionUpdate {
            id: id.clone(),
            output: output.clone(),
        }),
        XyEvent::ToolExecutionEnd {
            id,
            name,
            result,
            details,
            is_error,
        } => Ok(Event::ToolExecutionEnd {
            id: id.clone(),
            name: name.clone(),
            result: result.clone(),
            details: details.clone(),
            is_error: *is_error,
        }),
        XyEvent::CompactionStart { reason } => Ok(Event::CompactionStart {
            reason: reason.clone(),
        }),
        XyEvent::CompactionEnd {
            reason,
            outcome,
            summary,
            tokens_before,
            tokens_after,
            notice,
        } => {
            let (result, aborted, will_retry, error_message) = match outcome {
                CompactionOutcome::Completed => (Some("ok".to_string()), false, false, None),
                CompactionOutcome::Failed { error, will_retry } => {
                    (None, false, *will_retry, error.clone())
                }
                CompactionOutcome::Aborted => (None, true, false, None),
            };
            Ok(Event::CompactionEnd {
                result,
                aborted,
                reason: reason.clone(),
                will_retry,
                error_message,
                summary: summary.clone(),
                tokens_before: *tokens_before,
                tokens_after: *tokens_after,
                notice: notice.clone(),
            })
        }
        XyEvent::ContextTokenSettlement { estimate, reason } => Ok(Event::ContextTokenSettlement {
            tokens: estimate.tokens,
            provenance: estimate.provenance.as_str().to_string(),
            usage_tokens: estimate.usage_tokens,
            trailing_tokens: estimate.trailing_tokens,
            last_usage_index: estimate.last_usage_index,
            prompt_cache: prompt_cache_status(estimate.prompt_cache_read).to_string(),
            prompt_cache_tokens: prompt_cache_tokens(estimate.prompt_cache_read),
            reason: reason.clone(),
        }),
        XyEvent::ModelSelect { provider, model_id } => Ok(Event::ModelSelect {
            provider: provider.clone(),
            model_id: model_id.clone(),
        }),
        XyEvent::ThinkingLevelChanged { level } => Ok(Event::ThinkingLevelChanged {
            level: level.clone(),
        }),
        XyEvent::QueueUpdate { items } => Ok(Event::QueueUpdate {
            items: items.iter().map(queue_item_to_wire).collect(),
        }),
        XyEvent::TodoUpdated { list } => todo_updated_to_wire(list),
        XyEvent::WorkflowUpdated { workflow } => workflow_updated_to_wire(workflow),
        XyEvent::AutoRetryStart {
            attempt,
            max_retries,
            delay_ms,
        } => Ok(Event::AutoRetryStart {
            attempt: *attempt,
            max_retries: *max_retries,
            delay_ms: *delay_ms,
        }),
        XyEvent::AutoRetryEnd { success, attempt } => Ok(Event::AutoRetryEnd {
            success: *success,
            attempt: *attempt,
        }),
        XyEvent::Error(err) => Ok(Event::Error {
            kind: err.kind.clone(),
            message: err.message.clone(),
        }),
        XyEvent::SessionInfoChanged { key, value } => Ok(Event::SessionInfoChanged {
            key: key.clone(),
            value: value.clone(),
        }),
    }
}

// @llmanspec:req:r3370#信封往返推进
pub fn event_from_wire(event: &Event) -> Result<XyEvent, WireEventError> {
    match event {
        Event::AgentStart { session_id, model } => Ok(XyEvent::AgentStart {
            session_id: session_id.clone(),
            model: model.clone(),
        }),
        Event::AgentEnd { reason } => Ok(XyEvent::AgentEnd {
            messages: Vec::new(),
            reason: reason.map(agent_end_reason_from_wire),
        }),
        Event::StepStart { step_index } => Ok(XyEvent::StepStart {
            step_index: *step_index,
        }),
        Event::StepEnd { step_index } => Ok(XyEvent::StepEnd {
            step_index: *step_index,
        }),
        Event::MessageStart { role, message } => message_start_from_wire(role, message),
        Event::MessageUpdate { message } => message_update_from_wire(message),
        Event::MessageEnd { role, message } => message_end_from_wire(role, message),
        Event::TextDelta { text } => Ok(XyEvent::TextDelta(text.clone())),
        Event::ThinkingDelta { text } => Ok(XyEvent::ThinkingDelta(text.clone())),
        Event::ToolExecutionStart { id, name, args } => Ok(XyEvent::ToolExecutionStart {
            id: id.clone(),
            name: name.clone(),
            args: args.clone(),
        }),
        Event::ToolExecutionUpdate { id, output } => Ok(XyEvent::ToolExecutionUpdate {
            id: id.clone(),
            output: output.clone(),
        }),
        Event::ToolExecutionEnd {
            id,
            name,
            result,
            details,
            is_error,
        } => Ok(XyEvent::ToolExecutionEnd {
            id: id.clone(),
            name: name.clone(),
            result: result.clone(),
            details: details.clone(),
            is_error: *is_error,
        }),
        Event::CompactionStart { reason } => Ok(XyEvent::CompactionStart {
            reason: reason.clone(),
        }),
        Event::CompactionEnd {
            aborted,
            reason,
            will_retry,
            error_message,
            summary,
            tokens_before,
            tokens_after,
            notice,
            ..
        } => {
            let outcome = if *aborted {
                CompactionOutcome::Aborted
            } else if let Some(err) = error_message {
                CompactionOutcome::Failed {
                    error: Some(err.clone()),
                    will_retry: *will_retry,
                }
            } else {
                CompactionOutcome::Completed
            };
            Ok(XyEvent::CompactionEnd {
                reason: reason.clone(),
                outcome,
                summary: summary.clone(),
                tokens_before: *tokens_before,
                tokens_after: *tokens_after,
                notice: notice.clone(),
            })
        }
        Event::ContextTokenSettlement {
            tokens,
            provenance,
            usage_tokens,
            trailing_tokens,
            last_usage_index,
            prompt_cache,
            prompt_cache_tokens,
            reason,
            ..
        } => Ok(XyEvent::ContextTokenSettlement {
            estimate: ContextTokenEstimate {
                tokens: *tokens,
                provenance: TokenProvenance::from_key(provenance),
                usage_tokens: *usage_tokens,
                trailing_tokens: *trailing_tokens,
                last_usage_index: *last_usage_index,
                prompt_cache_read: prompt_cache_from_wire(prompt_cache, *prompt_cache_tokens),
            },
            reason: reason.clone(),
        }),
        Event::ModelSelect { provider, model_id } => Ok(XyEvent::ModelSelect {
            provider: provider.clone(),
            model_id: model_id.clone(),
        }),
        Event::ThinkingLevelChanged { level } => Ok(XyEvent::ThinkingLevelChanged {
            level: level.clone(),
        }),
        Event::QueueUpdate { items } => Ok(XyEvent::QueueUpdate {
            items: items.iter().map(queue_item_from_wire).collect(),
        }),
        Event::TodoUpdated { list } => todo_updated_from_wire(list),
        Event::WorkflowUpdated { workflow } => workflow_updated_from_wire(workflow),
        Event::AutoRetryStart {
            attempt,
            max_retries,
            delay_ms,
        } => Ok(XyEvent::AutoRetryStart {
            attempt: *attempt,
            max_retries: *max_retries,
            delay_ms: *delay_ms,
        }),
        Event::AutoRetryEnd { success, attempt } => Ok(XyEvent::AutoRetryEnd {
            success: *success,
            attempt: *attempt,
        }),
        Event::Error { kind, message } => Ok(XyEvent::Error(XyEventError::new(kind, message))),
        Event::SessionInfoChanged { key, value } => Ok(XyEvent::SessionInfoChanged {
            key: key.clone(),
            value: value.clone(),
        }),
        Event::Unknown => Err(WireEventError::Unknown),
    }
}

fn agent_end_reason_to_wire(reason: AgentEndReason) -> WireAgentEndReason {
    match reason {
        AgentEndReason::UserCancel => WireAgentEndReason::UserCancel,
        AgentEndReason::ModelError => WireAgentEndReason::ModelError,
        AgentEndReason::MiddlewareStop => WireAgentEndReason::MiddlewareStop,
        AgentEndReason::MiddlewareFault => WireAgentEndReason::MiddlewareFault,
        AgentEndReason::ModalityUnsupported => WireAgentEndReason::ModalityUnsupported,
        AgentEndReason::StepLimit => WireAgentEndReason::StepLimit,
    }
}

fn agent_end_reason_from_wire(reason: WireAgentEndReason) -> AgentEndReason {
    match reason {
        WireAgentEndReason::UserCancel => AgentEndReason::UserCancel,
        WireAgentEndReason::ModelError => AgentEndReason::ModelError,
        WireAgentEndReason::MiddlewareStop => AgentEndReason::MiddlewareStop,
        WireAgentEndReason::MiddlewareFault => AgentEndReason::MiddlewareFault,
        WireAgentEndReason::ModalityUnsupported => AgentEndReason::ModalityUnsupported,
        WireAgentEndReason::StepLimit => AgentEndReason::StepLimit,
    }
}

fn to_value_opt(message: &Option<AgentMessage>) -> Result<Option<Value>, WireEventError> {
    message
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(WireEventError::from)
}

fn from_value_opt(message: &Option<Value>) -> Result<Option<AgentMessage>, WireEventError> {
    message
        .as_ref()
        .map(|value| serde_json::from_value(value.clone()))
        .transpose()
        .map_err(WireEventError::from)
}

fn todo_to_wire(list: &DomainTodoList) -> Result<WireTodoList, WireEventError> {
    reshape(list)
}

fn todo_from_wire(list: &WireTodoList) -> Result<DomainTodoList, WireEventError> {
    reshape(list)
}

fn reshape<T: Serialize, U: serde::de::DeserializeOwned>(value: &T) -> Result<U, WireEventError> {
    Ok(serde_json::from_value(serde_json::to_value(value)?)?)
}

fn prompt_cache_status(read: PromptCacheRead) -> &'static str {
    match read {
        PromptCacheRead::Tokens(_) => "hit",
        PromptCacheRead::NotReported => "unknown",
        PromptCacheRead::NotApplicable => "not_applicable",
    }
}

fn prompt_cache_tokens(read: PromptCacheRead) -> Option<u64> {
    match read {
        PromptCacheRead::Tokens(n) => Some(n),
        PromptCacheRead::NotReported | PromptCacheRead::NotApplicable => None,
    }
}

fn prompt_cache_from_wire(status: &str, tokens: Option<u64>) -> PromptCacheRead {
    match status {
        "hit" => tokens.map_or(PromptCacheRead::NotReported, PromptCacheRead::Tokens),
        "unknown" => PromptCacheRead::NotReported,
        "" | "not_applicable" => PromptCacheRead::NotApplicable,
        _ => PromptCacheRead::NotReported,
    }
}

fn message_start_to_wire(
    role: &str,
    message: &Option<AgentMessage>,
) -> Result<Event, WireEventError> {
    Ok(Event::MessageStart {
        role: role.to_string(),
        message: to_value_opt(message)?,
    })
}

fn message_update_to_wire(message: &Option<AgentMessage>) -> Result<Event, WireEventError> {
    Ok(Event::MessageUpdate {
        message: to_value_opt(message)?,
    })
}

fn message_end_to_wire(
    role: &str,
    message: &Option<AgentMessage>,
) -> Result<Event, WireEventError> {
    Ok(Event::MessageEnd {
        role: role.to_string(),
        message: to_value_opt(message)?,
    })
}

fn todo_updated_to_wire(list: &DomainTodoList) -> Result<Event, WireEventError> {
    Ok(Event::TodoUpdated {
        list: todo_to_wire(list)?,
    })
}

fn workflow_updated_to_wire(
    workflow: &xylitol_plugin_sdk::session::Workflow,
) -> Result<Event, WireEventError> {
    Ok(Event::WorkflowUpdated {
        workflow: serde_json::to_value(workflow)?,
    })
}

fn message_start_from_wire(role: &str, message: &Option<Value>) -> Result<XyEvent, WireEventError> {
    Ok(XyEvent::MessageStart {
        role: role.to_string(),
        message: from_value_opt(message)?,
    })
}

fn message_update_from_wire(message: &Option<Value>) -> Result<XyEvent, WireEventError> {
    Ok(XyEvent::MessageUpdate {
        message: from_value_opt(message)?,
    })
}

fn message_end_from_wire(role: &str, message: &Option<Value>) -> Result<XyEvent, WireEventError> {
    Ok(XyEvent::MessageEnd {
        role: role.to_string(),
        message: from_value_opt(message)?,
    })
}

fn todo_updated_from_wire(list: &WireTodoList) -> Result<XyEvent, WireEventError> {
    Ok(XyEvent::TodoUpdated {
        list: todo_from_wire(list)?,
    })
}

fn workflow_updated_from_wire(workflow: &Value) -> Result<XyEvent, WireEventError> {
    Ok(XyEvent::WorkflowUpdated {
        workflow: serde_json::from_value::<xylitol_plugin_sdk::session::Workflow>(
            workflow.clone(),
        )?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xylitol_plugin_sdk::session::{
        TodoItem, TodoStatus, Workflow, WorkflowRisk, WorkflowTask, WorkflowTaskStatus,
    };

    fn sample_estimate() -> ContextTokenEstimate {
        ContextTokenEstimate {
            tokens: 42,
            provenance: TokenProvenance::Api,
            usage_tokens: 40,
            trailing_tokens: 2,
            last_usage_index: Some(3),
            ..Default::default()
        }
    }

    #[test]
    fn every_domain_variant_round_trips() {
        let todo = DomainTodoList::new(vec![TodoItem {
            id: "1".into(),
            content: "write tests".into(),
            status: TodoStatus::InProgress,
        }]);
        let cases: Vec<XyEvent> = vec![
            XyEvent::AgentStart {
                session_id: "s0".into(),
                model: "m".into(),
            },
            XyEvent::AgentEnd {
                messages: Vec::new(),
                reason: Some(AgentEndReason::StepLimit),
            },
            XyEvent::StepStart { step_index: 1 },
            XyEvent::StepEnd { step_index: 1 },
            XyEvent::MessageStart {
                role: "assistant".into(),
                message: Some(AgentMessage::assistant("start")),
            },
            XyEvent::MessageUpdate {
                message: Some(AgentMessage::assistant("partial")),
            },
            XyEvent::MessageEnd {
                role: "assistant".into(),
                message: Some(AgentMessage::assistant("done")),
            },
            XyEvent::TextDelta("a".into()),
            XyEvent::ThinkingDelta("b".into()),
            XyEvent::ToolExecutionStart {
                id: "t".into(),
                name: "read".into(),
                args: serde_json::json!({"path": "a"}),
            },
            XyEvent::ToolExecutionUpdate {
                id: "t".into(),
                output: "o".into(),
            },
            XyEvent::ToolExecutionEnd {
                id: "t".into(),
                name: "read".into(),
                result: "r".into(),
                details: None,
                is_error: true,
            },
            XyEvent::CompactionStart {
                reason: "threshold".into(),
            },
            XyEvent::CompactionEnd {
                reason: "threshold".into(),
                outcome: CompactionOutcome::Failed {
                    error: Some("boom".into()),
                    will_retry: true,
                },
                summary: Some("s".into()),
                tokens_before: Some(100),
                tokens_after: Some(40),
                notice: Some("n".into()),
            },
            XyEvent::ContextTokenSettlement {
                estimate: sample_estimate(),
                reason: "usage".into(),
            },
            XyEvent::ModelSelect {
                provider: "p".into(),
                model_id: "m".into(),
            },
            XyEvent::ThinkingLevelChanged {
                level: "high".into(),
            },
            XyEvent::QueueUpdate {
                items: vec![
                    xylitol_plugin_sdk::session::QueueItem {
                        id: "q1".into(),
                        kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                        preview: "hi".into(),
                    },
                    xylitol_plugin_sdk::session::QueueItem {
                        id: "q2".into(),
                        kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                        preview: "yo".into(),
                    },
                ],
            },
            XyEvent::TodoUpdated { list: todo },
            XyEvent::WorkflowUpdated {
                workflow: workflow_fixture(),
            },
            XyEvent::AutoRetryStart {
                attempt: 1,
                max_retries: 3,
                delay_ms: 500,
            },
            XyEvent::AutoRetryEnd {
                success: true,
                attempt: 1,
            },
            XyEvent::Error(XyEventError::new("Provider", "boom")),
            XyEvent::SessionInfoChanged {
                key: "name".into(),
                value: serde_json::json!("demo"),
            },
        ];
        assert_eq!(cases.len(), 24);
        for case in &cases {
            let wire = event_to_wire(case).expect("to wire");
            let back = event_from_wire(&wire).expect("from wire");
            assert_eq!(
                format!("{back:?}"),
                format!("{case:?}"),
                "round trip {}",
                case.description()
            );
        }
    }

    #[test]
    fn settlement_prompt_cache_tri_state_round_trips() {
        for read in [
            PromptCacheRead::Tokens(7),
            PromptCacheRead::NotReported,
            PromptCacheRead::NotApplicable,
        ] {
            let mut estimate = sample_estimate();
            estimate.prompt_cache_read = read;
            let event = XyEvent::ContextTokenSettlement {
                estimate,
                reason: "turn_settled".into(),
            };
            let wire = event_to_wire(&event).expect("to wire");
            match &wire {
                Event::ContextTokenSettlement {
                    prompt_cache,
                    prompt_cache_tokens,
                    ..
                } => match read {
                    PromptCacheRead::Tokens(n) => {
                        assert_eq!(prompt_cache, "hit");
                        assert_eq!(*prompt_cache_tokens, Some(n));
                    }
                    PromptCacheRead::NotReported => {
                        assert_eq!(prompt_cache, "unknown");
                        assert_eq!(*prompt_cache_tokens, None);
                    }
                    PromptCacheRead::NotApplicable => {
                        assert_eq!(prompt_cache, "not_applicable");
                        assert_eq!(*prompt_cache_tokens, None);
                    }
                },
                other => panic!("expected settlement, got {other:?}"),
            }
            let back = event_from_wire(&wire).expect("from wire");
            match back {
                XyEvent::ContextTokenSettlement { estimate, .. } => {
                    assert_eq!(estimate.prompt_cache_read, read);
                }
                other => panic!("expected settlement, got {}", other.description()),
            }
        }

        let wire = Event::ContextTokenSettlement {
            tokens: 1,
            provenance: "Api".into(),
            usage_tokens: 1,
            trailing_tokens: 0,
            last_usage_index: None,
            prompt_cache: "mystery".into(),
            prompt_cache_tokens: Some(9),
            reason: "turn_settled".into(),
        };
        match event_from_wire(&wire).expect("unknown cache status") {
            XyEvent::ContextTokenSettlement { estimate, .. } => {
                assert_eq!(estimate.prompt_cache_read, PromptCacheRead::NotReported);
            }
            other => panic!("expected settlement, got {}", other.description()),
        }
    }

    #[test]
    fn agent_end_drops_nonempty_messages_on_the_wire_by_design() {
        let event = XyEvent::AgentEnd {
            messages: vec![AgentMessage::user("kept face-locally only")],
            reason: Some(AgentEndReason::UserCancel),
        };
        let wire = event_to_wire(&event).expect("to wire");
        assert_eq!(
            wire,
            Event::AgentEnd {
                reason: Some(WireAgentEndReason::UserCancel)
            }
        );
        let back = event_from_wire(&wire).expect("from wire");
        assert!(
            matches!(back, XyEvent::AgentEnd { ref messages, .. } if messages.is_empty()),
            "wire AgentEnd must rebuild with empty messages, got {back:?}"
        );
    }

    #[test]
    fn unknown_wire_variant_is_reported_not_panicked() {
        let err = event_from_wire(&Event::Unknown).expect_err("unknown");
        assert!(matches!(err, WireEventError::Unknown));
    }

    #[test]
    fn todo_updated_keeps_items_field_by_field() {
        let list = DomainTodoList::new(vec![TodoItem {
            id: "a".into(),
            content: "c".into(),
            status: TodoStatus::Completed,
        }]);
        let wire = event_to_wire(&XyEvent::TodoUpdated { list: list.clone() }).expect("wire");
        let Event::TodoUpdated { list: wire_list } = &wire else {
            panic!("expected todo_updated");
        };
        assert_eq!(wire_list.items.len(), 1);
        assert_eq!(wire_list.items[0].id, "a");
        assert_eq!(wire_list.items[0].content, "c");
        let back = event_from_wire(&wire).expect("back");
        assert!(matches!(back, XyEvent::TodoUpdated { list: ref l } if *l == list));
    }

    fn workflow_fixture() -> Workflow {
        let sub_workflow = Workflow {
            goal: "sub goal".into(),
            tasks: vec![WorkflowTask {
                id: "sub-1".into(),
                description: "nested task".into(),
                depends_on: Vec::new(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                tools: Vec::new(),
                risk: WorkflowRisk::High,
                verification: None,
                rollback: None,
                requires_human: true,
                status: WorkflowTaskStatus::Blocked,
                output_ref: None,
                sub_workflow: None,
            }],
            resume_cursor: Some("sub-cursor".into()),
            updated_at: 2,
        };
        Workflow {
            goal: "main goal".into(),
            tasks: vec![
                WorkflowTask {
                    id: "t1".into(),
                    description: "full task".into(),
                    depends_on: vec!["t0".into()],
                    inputs: vec!["in".into()],
                    outputs: vec!["out".into()],
                    tools: vec!["read".into()],
                    risk: WorkflowRisk::High,
                    verification: Some("check".into()),
                    rollback: Some("undo".into()),
                    requires_human: true,
                    status: WorkflowTaskStatus::InProgress,
                    output_ref: Some("out-ref".into()),
                    sub_workflow: Some(Box::new(sub_workflow)),
                },
                WorkflowTask {
                    id: "t2".into(),
                    description: "minimal task".into(),
                    depends_on: Vec::new(),
                    inputs: Vec::new(),
                    outputs: Vec::new(),
                    tools: Vec::new(),
                    risk: WorkflowRisk::Low,
                    verification: None,
                    rollback: None,
                    requires_human: false,
                    status: WorkflowTaskStatus::Pending,
                    output_ref: None,
                    sub_workflow: None,
                },
            ],
            resume_cursor: Some("cursor".into()),
            updated_at: 42,
        }
    }

    #[test]
    fn workflow_updated_keeps_fields_by_field() {
        let workflow = workflow_fixture();
        let wire = event_to_wire(&XyEvent::WorkflowUpdated {
            workflow: workflow.clone(),
        })
        .expect("wire");
        let Event::WorkflowUpdated { workflow: value } = &wire else {
            panic!("expected workflow_updated");
        };
        assert_eq!(value["goal"], "main goal");
        assert_eq!(value["resume_cursor"], "cursor");
        assert_eq!(value["updated_at"], 42);
        let tasks = value["tasks"].as_array().expect("tasks array");
        assert_eq!(tasks.len(), 2);
        let full = &tasks[0];
        assert_eq!(full["id"], "t1");
        assert_eq!(full["description"], "full task");
        assert_eq!(full["depends_on"][0], "t0");
        assert_eq!(full["inputs"][0], "in");
        assert_eq!(full["outputs"][0], "out");
        assert_eq!(full["tools"][0], "read");
        assert_eq!(full["risk"], "high");
        assert_eq!(full["status"], "in_progress");
        assert_eq!(full["requires_human"], true);
        assert_eq!(full["verification"], "check");
        assert_eq!(full["rollback"], "undo");
        assert_eq!(full["output_ref"], "out-ref");
        assert_eq!(full["sub_workflow"]["goal"], "sub goal");
        assert_eq!(full["sub_workflow"]["resume_cursor"], "sub-cursor");
        assert_eq!(full["sub_workflow"]["tasks"][0]["id"], "sub-1");
        assert_eq!(full["sub_workflow"]["tasks"][0]["risk"], "high");
        assert_eq!(full["sub_workflow"]["tasks"][0]["status"], "blocked");
        assert_eq!(full["sub_workflow"]["tasks"][0]["requires_human"], true);
        let minimal = &tasks[1];
        assert_eq!(minimal["id"], "t2");
        assert_eq!(minimal["risk"], "low");
        assert_eq!(minimal["status"], "pending");
        assert_eq!(minimal["requires_human"], false);
        for absent in ["verification", "rollback", "output_ref", "sub_workflow"] {
            assert!(
                minimal.get(absent).is_none(),
                "None optional field must stay off the wire: {absent}"
            );
        }
        let back = event_from_wire(&wire).expect("from wire");
        assert!(
            matches!(back, XyEvent::WorkflowUpdated { workflow: ref w } if *w == workflow),
            "round trip must keep the workflow payload field by field"
        );
    }
}
