use super::*;
use serde_json::Value;
use xylitol_plugin_sdk::CompactionOutcome;
use xylitol_plugin_sdk::message::{AgentMessage, AgentPart};
use xylitol_wire::{event_from_wire, event_to_wire};

fn assistant_end() -> XyEvent {
    XyEvent::AgentEnd {
        reason: None,
        messages: Vec::<AgentMessage>::new(),
    }
}

#[test]
fn agent_end_reason_adds_scroll_notice() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            messages: Vec::new(),
            reason: Some(xylitol_plugin_sdk::AgentEndReason::StepLimit),
        },
    );
    assert!(
        model
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::ScrollNotice { text } if text == "Step limit reached")),
        "{:?}",
        model.entries
    );
}

#[test]
fn live_goal_continuation_renders_as_system_message() {
    let mut model = UiModel::new();
    let message = AgentMessage::user_parts(vec![AgentPart::text(
        "<system-reminder>目标尚未达成，继续推进。\nmore</system-reminder>",
    )]);
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "user".into(),
            message: Some(message),
        },
    );
    assert!(
        matches!(
            model.entries.last(),
            Some(UiEntry::SystemMessage { text })
                if text.contains("目标尚未达成") && !text.contains("<system-reminder>")
        ),
        "{:?}",
        model.entries
    );
}

#[test]
fn live_plain_user_message_stays_user_bubble() {
    let mut model = UiModel::new();
    let message = AgentMessage::user_parts(vec![AgentPart::text("hello")]);
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "user".into(),
            message: Some(message),
        },
    );
    assert!(
        matches!(model.entries.last(), Some(UiEntry::User { text }) if text == "hello"),
        "{:?}",
        model.entries
    );
}

#[test]
fn system_reminder_detection_requires_full_wrapping() {
    assert_eq!(
        system_reminder_body("<system-reminder>x</system-reminder>"),
        Some("x")
    );
    assert_eq!(
        system_reminder_body("<system-reminder>\nx\n</system-reminder>"),
        Some("x")
    );
    assert_eq!(
        system_reminder_body("hi <system-reminder>x</system-reminder>"),
        None
    );
    assert_eq!(system_reminder_body("<system-reminder>x"), None);
}

#[test]
fn agent_end_keeps_busy_while_follow_up_queue_nonempty() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qf0".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "f0".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qf1".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "f1".into(),
                },
            ],
        },
    );
    apply_xy_event(&mut model, &assistant_end());
    assert_eq!(model.phase, UiPhase::Busy, "status: {:?}", model.status);
    assert_eq!(model.status.as_deref(), Some("Follow-up pending"));
    apply_xy_event(&mut model, &XyEvent::QueueUpdate { items: vec![] });
    apply_xy_event(&mut model, &assistant_end());
    assert_eq!(model.phase, UiPhase::Idle);
}

#[test]
fn agent_end_user_cancel_dedupes_with_abort_notice() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::aborted());
    apply_xy_event(
        &mut model,
        &XyEvent::AgentEnd {
            messages: Vec::new(),
            reason: Some(xylitol_plugin_sdk::AgentEndReason::UserCancel),
        },
    );
    let notices: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::ScrollNotice { text } if text == "Operation aborted" => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{:?}", model.entries);
}

#[test]
fn text_deltas_commit_on_message_end() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "assistant".into(),
            message: None,
        },
    );
    apply_xy_event(&mut model, &XyEvent::TextDelta("Hello".into()));
    apply_xy_event(&mut model, &XyEvent::TextDelta("!".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::MessageEnd {
            role: "assistant".into(),
            message: None,
        },
    );
    assert!(
        model
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Assistant { text } if text == "Hello!"))
    );
    assert_eq!(model.streaming_assistant, "");
}

#[test]
fn turn_end_does_not_idle() {
    let mut model = UiModel::new();
    model.begin_run("x");
    apply_xy_event(&mut model, &XyEvent::StepStart { step_index: 0 });
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionStart {
            id: "1".into(),
            name: "read".into(),
            args: Value::Null,
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionEnd {
            id: "1".into(),
            name: "read".into(),
            result: "ok".into(),
            details: None,
            is_error: false,
        },
    );
    apply_xy_event(&mut model, &XyEvent::StepEnd { step_index: 0 });
    assert_eq!(model.phase, UiPhase::Busy);
    assert!(model.status.is_some());
}

#[test]
fn tool_start_path_preview_matches_after_wire_roundtrip() {
    let event = XyEvent::ToolExecutionStart {
        id: "read-1".into(),
        name: "read".into(),
        args: serde_json::json!({"path": "README.md"}),
    };

    let mut local = UiModel::new();
    apply_xy_event(&mut local, &event);

    let wire = event_to_wire(&event).expect("ToolStart is wire-visible");
    let encoded = serde_json::to_value(&wire).expect("wire serializes");
    let decoded: xylitol_protocol::Event =
        serde_json::from_value(encoded).expect("wire deserializes");
    let remote_event = event_from_wire(&decoded).expect("roundtrip succeeds");
    let mut remote = UiModel::new();
    apply_xy_event(&mut remote, &remote_event);

    let preview = |model: &UiModel| -> String {
        model
            .entries
            .iter()
            .find_map(|entry| match entry {
                UiEntry::Tool { args_preview, .. } => Some(args_preview.clone()),
                _ => None,
            })
            .expect("tool entry")
    };
    assert_eq!(preview(&local), preview(&remote));
    assert!(preview(&remote).contains("README.md"));
    assert_ne!(preview(&remote), "Read ...");
}

#[test]
fn todo_block_humanized_and_checklist_rides_typed_event() {
    use xylitol_plugin_sdk::session::{TodoItem, TodoList, TodoStatus};

    let mut model = UiModel::new();
    model.begin_run("plan");
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionStart {
            id: "td1".into(),
            name: "todo_rewrite".into(),
            args: serde_json::json!({"items": [
                {"id": "a", "content": "one", "status": "in_progress"},
                {"id": "b", "content": "two"}
            ]}),
        },
    );
    let tool = |model: &UiModel| -> (String, String) {
        model
            .entries
            .iter()
            .find_map(|e| match e {
                UiEntry::Tool {
                    id,
                    args_preview,
                    output,
                    ..
                } if id == "td1" => Some((args_preview.clone(), output.clone())),
                _ => None,
            })
            .expect("todo tool entry")
    };
    let (preview, _) = tool(&model);
    assert_eq!(preview, "2 items · 1 in progress");
    assert!(!preview.contains('{'), "att13: no args JSON in preview");

    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionEnd {
            id: "td1".into(),
            name: "todo_rewrite".into(),
            result: r#"{"items":[{"id":"a","content":"one","status":"in_progress"},{"id":"b","content":"two","status":"pending"}]}"#.into(),
            details: None,
            is_error: false,
        },
    );
    let (_, output) = tool(&model);
    assert_eq!(output, "[~] one\n[ ] two");
    assert!(
        model.todo.is_empty(),
        "atd13: End alone MUST NOT upsert the 待办栏"
    );

    apply_xy_event(
        &mut model,
        &XyEvent::TodoUpdated {
            list: TodoList::new(vec![
                TodoItem {
                    id: "a".into(),
                    content: "one".into(),
                    status: TodoStatus::InProgress,
                },
                TodoItem {
                    id: "b".into(),
                    content: "two".into(),
                    status: TodoStatus::Pending,
                },
            ]),
        },
    );
    assert_eq!(model.todo.items.len(), 2);
    assert_eq!(model.todo.items[0].content, "one");
    assert_eq!(model.todo.items[0].status, TodoStatus::InProgress);
    assert_eq!(model.todo.items[1].content, "two");

    apply_xy_event(
        &mut model,
        &XyEvent::TodoUpdated {
            list: TodoList::default(),
        },
    );
    assert!(
        model.todo.is_empty(),
        "empty TodoUpdated MUST clear the 待办栏"
    );
}

#[test]
fn message_update_tool_path_matches_after_wire_roundtrip() {
    use xylitol_plugin_sdk::message::{AgentMessage, AgentPart, XyLlmMessage};

    let message = AgentMessage::Llm(XyLlmMessage::AssistantMessage {
        content: vec![AgentPart::ToolCall {
            id: "read-1".into(),
            name: "read".into(),
            arguments: serde_json::json!({"path": "README.md"}),
        }],
        stop_reason: None,
        usage: None,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
        response_id: None,
        error_message: None,
        timestamp: 0,
        diagnostics: Vec::new(),
    });
    let event = XyEvent::MessageUpdate {
        message: Some(message),
    };

    let mut local = UiModel::new();
    apply_xy_event(&mut local, &event);

    let wire = event_to_wire(&event).expect("MessageUpdate is wire-visible");
    let encoded = serde_json::to_value(&wire).expect("wire serializes");
    let decoded: xylitol_protocol::Event =
        serde_json::from_value(encoded).expect("wire deserializes");
    let remote_event = event_from_wire(&decoded).expect("roundtrip succeeds");
    let mut remote = UiModel::new();
    apply_xy_event(&mut remote, &remote_event);

    let preview = |model: &UiModel| -> String {
        model
            .entries
            .iter()
            .find_map(|entry| match entry {
                UiEntry::Tool { args_preview, .. } => Some(args_preview.clone()),
                _ => None,
            })
            .expect("tool entry")
    };
    assert_eq!(preview(&local), preview(&remote));
    assert!(preview(&remote).contains("README.md"));
}

#[test]
fn agent_end_idles_when_follow_up_empty() {
    let mut model = UiModel::new();
    model.begin_run("x");
    apply_xy_event(&mut model, &XyEvent::QueueUpdate { items: vec![] });
    apply_xy_event(&mut model, &assistant_end());
    assert_eq!(model.phase, UiPhase::Idle);
    assert_eq!(model.status, None);
}

#[test]
fn agent_end_stays_busy_with_follow_up() {
    let mut model = UiModel::new();
    model.begin_run("x");
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![xylitol_plugin_sdk::session::QueueItem {
                id: "qf0".into(),
                kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                preview: "f0".into(),
            }],
        },
    );
    apply_xy_event(&mut model, &assistant_end());
    assert_eq!(model.phase, UiPhase::Busy);
    assert_eq!(model.queue.follow_up_count, 1);
}

#[test]
fn queue_update_sets_badge() {
    let mut model = UiModel::new();
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qs0".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                    preview: "s0".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qs1".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                    preview: "s1".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qf0".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "f0".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qf1".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "f1".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "qf2".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "f2".into(),
                },
            ],
        },
    );
    assert_eq!(
        model.queue,
        QueueBadge {
            steer_count: 2,
            follow_up_count: 3
        }
    );
}

#[test]
fn root_stream_keeps_later_steer_out_of_the_follow_up_lane() {
    let mut model = UiModel::new();
    for text in ["t1", "t2"] {
        model.enqueue_steer_strip(text.into());
    }
    for text in ["t3", "t4"] {
        model.enqueue_follow_up_strip(text.into());
    }
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![
                xylitol_plugin_sdk::session::QueueItem {
                    id: "s2".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                    preview: "t2".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "f1".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "t1".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "f3".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "t3".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "f4".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "t4".into(),
                },
            ],
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![
                xylitol_plugin_sdk::session::QueueItem {
                    id: "s2".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                    preview: "t2".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "f3".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "t3".into(),
                },
                xylitol_plugin_sdk::session::QueueItem {
                    id: "f4".into(),
                    kind: xylitol_plugin_sdk::session::QueueItemKind::FollowUp,
                    preview: "t4".into(),
                },
            ],
        },
    );
    assert_eq!(
        model.pending_steer,
        vec!["t2".to_string()],
        "a later steer stays in the Steering lane while the root streams"
    );
    assert!(
        model.pending_follow_up.iter().any(|text| text == "t3"),
        "follow-ups stay in their own lane: {:?}",
        model.pending_follow_up
    );
    assert!(
        !model.pending_follow_up.iter().any(|text| text == "t2"),
        "t2 must not be repainted as Follow-up: {:?}",
        model.pending_follow_up
    );
}

#[test]
fn queue_update_trims_steer_lane_but_keeps_follow_up_rows() {
    let mut model = UiModel::new();
    model.enqueue_steer_strip("a".into());
    model.enqueue_steer_strip("b".into());
    model.enqueue_follow_up_strip("c".into());
    apply_xy_event(
        &mut model,
        &XyEvent::QueueUpdate {
            items: vec![xylitol_plugin_sdk::session::QueueItem {
                id: "qs0".into(),
                kind: xylitol_plugin_sdk::session::QueueItemKind::Steer,
                preview: "b".into(),
            }],
        },
    );
    assert_eq!(
        model.pending_steer,
        vec!["b".to_string()],
        "the steer lane trims to the host depth without dropping the live row"
    );
    assert_eq!(
        model.pending_follow_up,
        vec!["c".to_string()],
        "a follow-up row survives until its own turn commits to the transcript"
    );
}

#[test]
fn user_message_start_commits_steer_to_scrollback() {
    use xylitol_plugin_sdk::message::AgentMessage;

    let mut model = UiModel::new();
    model.begin_run("hello");
    model.enqueue_steer_strip("nudge".into());
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "user".into(),
            message: Some(AgentMessage::user("nudge")),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::MessageEnd {
            role: "user".into(),
            message: Some(AgentMessage::user("nudge")),
        },
    );
    apply_xy_event(&mut model, &XyEvent::QueueUpdate { items: vec![] });
    assert!(model.pending_steer.is_empty());
    let users: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::User { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["hello", "nudge"]);
}

#[test]
fn same_text_steer_inject_adds_second_user_bubble() {
    use xylitol_plugin_sdk::message::AgentMessage;

    let mut model = UiModel::new();
    model.begin_run("hello");
    model.enqueue_steer_strip("hello".into());
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "user".into(),
            message: Some(AgentMessage::user("hello")),
        },
    );
    let users: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::User { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["hello", "hello"]);
}

#[test]
fn queue_depth_trim_still_commits_the_same_text() {
    use xylitol_plugin_sdk::message::AgentMessage;

    let mut model = UiModel::new();
    model.begin_run("hello");
    model.enqueue_steer_strip("hello".into());
    apply_xy_event(&mut model, &XyEvent::QueueUpdate { items: vec![] });
    assert!(
        model.pending_steer.is_empty(),
        "host depth zero retires the painted steer row"
    );
    apply_xy_event(
        &mut model,
        &XyEvent::MessageStart {
            role: "user".into(),
            message: Some(AgentMessage::user("hello")),
        },
    );
    let users: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::User { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, ["hello", "hello"]);
}

#[test]
fn aborted_error_is_system_note_and_idles() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::aborted());
    assert_eq!(model.phase, UiPhase::Idle);
    assert!(model.status.is_none());
    assert!(model.entries.iter().any(|e| matches!(
        e,
        UiEntry::ScrollNotice { text } if text == "Operation aborted" || text == "Aborted"
    )));
    assert!(
        !model
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::Error { .. }))
    );
}

#[test]
fn note_bash_cancelled_does_not_emit_aborted() {
    let mut model = UiModel::new();
    model.begin_bash_block("sleep 1", false);
    model.note_bash_cancelled();
    assert!(model.entries.iter().any(|e| matches!(
        e,
        UiEntry::Bash {
            status: BashBlockStatus::Cancelled,
            output,
            ..
        } if output.contains("(cancelled)")
    )));
    assert!(!model.entries.iter().any(|e| matches!(
        e,
        UiEntry::ScrollNotice { text }
            if text == "Aborted" || text == "Operation aborted"
    )));
}

#[test]
fn note_user_abort_allows_second_abort_after_new_command() {
    let mut model = UiModel::new();
    model.note_user_abort();
    model.entries.push(UiEntry::ScrollNotice {
        text: "$ sleep 2".into(),
    });
    model.note_user_abort();
    let n = model
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e,
                UiEntry::ScrollNotice { text }
                    if text == "Operation aborted" || text == "Aborted"
            )
        })
        .count();
    assert_eq!(
        n, 2,
        "each agent abort must show abort note: {:?}",
        model.entries
    );
}

#[test]
fn note_user_abort_dedupes_with_error_aborted() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    model.note_user_abort();
    apply_xy_event(&mut model, &XyEvent::aborted());
    let n = model
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e,
                UiEntry::ScrollNotice { text }
                    if text == "Operation aborted"
                        || text == "Aborted"
                        || text == "aborted"
            )
        })
        .count();
    assert_eq!(n, 1, "must not duplicate abort notes");
    assert_eq!(model.phase, UiPhase::Idle);
}

#[test]
fn note_user_abort_keeps_flushed_partial() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::TextDelta("hello partial".into()));
    model.note_user_abort();
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Assistant { text } if text.contains("hello partial")
        )),
        "abort must keep streamed assistant: {:?}",
        model.entries
    );
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::ScrollNotice { text } if text == "Operation aborted"
        )),
        "expected abort footer: {:?}",
        model.entries
    );
    assert!(model.streaming_assistant.is_empty());
}

#[test]
fn config_error_is_sticky_error_row() {
    use xylitol_plugin_sdk::lifecycle::XyEventError;
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::Error(XyEventError::new(
            "Config",
            "agent config error: no model configured",
        )),
    );
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Error { text } if text.contains("no model configured")
        )),
        "Config kind must be sticky Error: {:?}",
        model.entries
    );
    assert!(
        !model.entries.iter().any(|e| matches!(
            e,
            UiEntry::ScrollNotice { text } if text.contains("aborted") || text.contains("Aborted")
        )),
        "Config must not look like abort: {:?}",
        model.entries
    );
    assert_eq!(
        model.phase,
        UiPhase::Idle,
        "Busy + empty follow-up + non-abort Error MUST idle: {:?}",
        model.phase
    );
    assert!(model.status.is_none(), "busy short word MUST clear");
}

#[test]
fn provider_error_is_sticky_error_row() {
    use xylitol_plugin_sdk::lifecycle::XyEventError;
    let mut model = UiModel::new();
    apply_xy_event(
        &mut model,
        &XyEvent::Error(XyEventError::new("Provider", "provider error: 503")),
    );
    assert!(model.entries.iter().any(|e| matches!(
        e,
        UiEntry::Error { text } if text.contains("503")
    )));
}

#[test]
fn provider_error_after_streaming_marks_truncated_assistant() {
    use xylitol_plugin_sdk::lifecycle::XyEventError;

    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::TextDelta("partial answer".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::Error(XyEventError::new("Provider", "stream error: reset")),
    );

    assert!(
        matches!(
            model.entries.as_slice(),
            [.., UiEntry::TruncatedAssistant { text }, UiEntry::Error { text: notice }]
                if text == "partial answer" && notice.contains("回复已截断")
        ),
        "streamed text must land as TruncatedAssistant before the error row: {:?}",
        model.entries
    );

    let mut activity = crate::activity_fold::ActivityFoldState::default();
    let lines = crate::widgets::render_scrollback(
        &model,
        crate::widgets::GlyphSet::from_env(),
        crate::layout::LayoutTheme::product_dark(),
        &crate::widgets::ScrollbackFold::default(),
        &mut activity,
        80,
        &mut crate::widgets::ScrollbackPaintCache::default(),
        &mut crate::widgets::FoldHitTable::default(),
    );
    let plain = xylitol_tui::utils::strip_ansi_codes(&lines.join("\n"));
    assert!(
        plain.contains("（已截断）"),
        "render frame must mark the truncated reply: {plain}"
    );
}

#[test]
fn metadata_events_do_not_panic() {
    let mut model = UiModel::new();
    apply_xy_event(
        &mut model,
        &XyEvent::ModelSelect {
            provider: "openai".into(),
            model_id: "gpt".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::ThinkingLevelChanged {
            level: "high".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::SessionInfoChanged {
            key: "k".into(),
            value: Value::Null,
        },
    );
    assert!(model.entries.is_empty());
    assert_eq!(model.phase, UiPhase::Idle);
}

#[test]
fn message_update_does_not_duplicate_deltas() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::TextDelta("Hello".into()));
    apply_xy_event(&mut model, &XyEvent::MessageUpdate { message: None });
    apply_xy_event(&mut model, &XyEvent::TextDelta("!".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::MessageEnd {
            role: "assistant".into(),
            message: None,
        },
    );
    let assistants: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(assistants, ["Hello!"]);
}

#[test]
fn thinking_elapsed_stops_at_first_text_delta() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::ThinkingDelta("plan…".into()));
    let start = std::time::Instant::now() - std::time::Duration::from_secs(2);
    model.thought_clock.pin_start_at(start);
    model
        .thought_clock
        .stamp_end_at(start + std::time::Duration::from_secs(2));
    apply_xy_event(&mut model, &XyEvent::TextDelta("Hello".into()));
    let thinking: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Thinking {
                text, elapsed_secs, ..
            } => Some((text.as_str(), *elapsed_secs)),
            _ => None,
        })
        .collect();
    assert_eq!(thinking, [("plan…", Some(2))]);
    assert!(model.streaming_thinking.is_empty());
    assert!(model.streaming_think_id.is_none());
    assert_eq!(model.streaming_assistant, "Hello");

    apply_xy_event(&mut model, &XyEvent::TextDelta(" world".into()));
    apply_xy_event(
        &mut model,
        &XyEvent::MessageEnd {
            role: "assistant".into(),
            message: None,
        },
    );
    let thinking_after: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Thinking { elapsed_secs, .. } => Some(*elapsed_secs),
            _ => None,
        })
        .collect();
    assert_eq!(
        thinking_after,
        [Some(2)],
        "later text / MessageEnd MUST NOT inflate thought wall-clock"
    );
    let assistants: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(assistants, ["Hello world"]);
}

#[test]
fn message_update_tool_intent_flushes_thinking_first() {
    use xylitol_plugin_sdk::message::{AgentMessage, AgentPart, XyLlmMessage};

    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(&mut model, &XyEvent::ThinkingDelta("plan…".into()));
    assert_eq!(
        model.streaming_think_id.as_deref(),
        Some(crate::bridge::STREAMING_THINK_ID)
    );
    assert!(
        model
            .entries
            .iter()
            .all(|e| !matches!(e, UiEntry::Thinking { .. })),
        "thinking still in streaming buffer"
    );

    let partial = AgentMessage::Llm(XyLlmMessage::AssistantMessage {
        content: vec![
            AgentPart::thinking("plan…"),
            AgentPart::ToolCall {
                id: "call-1".into(),
                name: "find".into(),
                arguments: serde_json::json!({"pattern": "**/*.md"}),
            },
        ],
        stop_reason: None,
        usage: None,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
        response_id: None,
        error_message: None,
        timestamp: 0,
        diagnostics: Vec::new(),
    });
    apply_xy_event(
        &mut model,
        &XyEvent::MessageUpdate {
            message: Some(partial),
        },
    );

    let kinds: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Thinking { .. } => Some("thinking"),
            UiEntry::Tool { name, .. } => Some(name.as_str()),
            UiEntry::Assistant { .. } => Some("assistant"),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        ["thinking", "find"],
        "scrollback must be thinking then tool, got {kinds:?}"
    );
    assert!(model.streaming_thinking.is_empty());
    assert!(model.streaming_think_id.is_none());
}

#[test]
fn message_update_creates_tool_before_execution() {
    use xylitol_plugin_sdk::message::{AgentMessage, AgentPart, XyLlmMessage};

    let mut model = UiModel::new();
    model.begin_run("hi");
    let partial = AgentMessage::Llm(XyLlmMessage::AssistantMessage {
        content: vec![AgentPart::ToolCall {
            id: "call-1".into(),
            name: "bash".into(),
            arguments: serde_json::json!({"command": "echo hi"}),
        }],
        stop_reason: None,
        usage: None,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
        response_id: None,
        error_message: None,
        timestamp: 0,
        diagnostics: Vec::new(),
    });
    apply_xy_event(
        &mut model,
        &XyEvent::MessageUpdate {
            message: Some(partial),
        },
    );
    let tools: Vec<_> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::Tool {
                id,
                args_preview,
                done,
                ..
            } => Some((id.as_str(), args_preview.as_str(), *done)),
            _ => None,
        })
        .collect();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].0, "call-1");
    assert!(tools[0].1.starts_with("$ echo"), "got {}", tools[0].1);
    assert!(!tools[0].2);

    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionStart {
            id: "call-1".into(),
            name: "bash".into(),
            args: serde_json::json!({"command": "echo hi"}),
        },
    );
    let tool_count = model
        .entries
        .iter()
        .filter(|e| matches!(e, UiEntry::Tool { .. }))
        .count();
    assert_eq!(
        tool_count, 1,
        "ToolExecutionStart must upsert, not duplicate"
    );
}

#[test]
fn message_update_streams_args_preview() {
    use xylitol_plugin_sdk::message::{AgentMessage, AgentPart, XyLlmMessage};

    let mut model = UiModel::new();
    model.begin_run("hi");
    let mk = |args: serde_json::Value| {
        AgentMessage::Llm(XyLlmMessage::AssistantMessage {
            content: vec![AgentPart::ToolCall {
                id: "call-1".into(),
                name: "read".into(),
                arguments: args,
            }],
            stop_reason: None,
            usage: None,
            api: String::new(),
            provider: String::new(),
            model: String::new(),
            response_id: None,
            error_message: None,
            timestamp: 0,
            diagnostics: Vec::new(),
        })
    };
    apply_xy_event(
        &mut model,
        &XyEvent::MessageUpdate {
            message: Some(mk(serde_json::json!({"path": "/tm"}))),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::MessageUpdate {
            message: Some(mk(serde_json::json!({"path": "/tmp/x.rs"}))),
        },
    );
    let preview = model
        .entries
        .iter()
        .find_map(|e| match e {
            UiEntry::Tool { args_preview, .. } => Some(args_preview.as_str()),
            _ => None,
        })
        .expect("tool row");
    assert_eq!(preview, "/tmp/x.rs");
    assert_eq!(
        model
            .entries
            .iter()
            .filter(|e| matches!(e, UiEntry::Tool { .. }))
            .count(),
        1
    );
}

#[test]
fn compaction_start_sets_status_and_placeholder() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionStart {
            reason: "auto: 90%".into(),
        },
    );
    assert_eq!(model.phase, UiPhase::Busy);
    assert_eq!(model.status.as_deref(), Some("Compacting"));
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Compaction {
                id: _,
                status: CompactionBlockStatus::Pending,
                ..
            }
        )),
        "expected pending compaction block, got {:?}",
        model.entries
    );
}

#[test]
fn compaction_end_restores_working() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionStart {
            reason: "manual".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionEnd {
            reason: "manual".into(),
            outcome: CompactionOutcome::Completed,
            summary: Some("session summary".into()),
            tokens_before: Some(42_000),
            tokens_after: None,
            notice: None,
        },
    );
    assert_eq!(model.status.as_deref(), Some("Working"));
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Compaction {
                id: _,
                status: CompactionBlockStatus::Complete,
                tokens_before: 42_000,
                ..
            }
        )),
        "expected complete compaction block, got {:?}",
        model.entries
    );
}

#[test]
fn compaction_end_notice_tail_inserts_scroll_notice() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionStart {
            reason: "threshold".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionEnd {
            reason: "threshold".into(),
            outcome: CompactionOutcome::Completed,
            summary: Some("s".into()),
            tokens_before: Some(35_840),
            tokens_after: Some(3_712),
            notice: Some("Context still ~3712 tokens after compaction".into()),
        },
    );
    let notice_pos = model.entries.iter().position(
        |e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("Context still ~3712")),
    );
    assert!(
        notice_pos.is_some(),
        "diagnostic must land as a scroll notice: {:?}",
        model.entries
    );
    let block_pos = model
        .entries
        .iter()
        .position(|e| matches!(e, UiEntry::Compaction { .. }))
        .expect("compaction block");
    assert!(notice_pos.unwrap() > block_pos);
}

#[test]
fn compaction_end_aborted_restores_working() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionStart {
            reason: "manual".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::CompactionEnd {
            reason: "manual".into(),
            outcome: CompactionOutcome::Aborted,
            summary: None,
            tokens_before: None,
            tokens_after: None,
            notice: None,
        },
    );
    assert_eq!(model.status.as_deref(), Some("Working"));
    assert!(
        model.entries.iter().any(|e| matches!(
            e,
            UiEntry::Compaction {
                id: _,
                status: CompactionBlockStatus::Failed,
                ..
            }
        )),
        "expected failed compaction block, got {:?}",
        model.entries
    );
}

#[test]
fn auto_retry_start_sets_status() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryStart {
            attempt: 2,
            max_retries: 5,
            delay_ms: 100,
        },
    );
    assert_eq!(model.status.as_deref(), Some("Retry 2/5"));
}

#[test]
fn auto_retry_end_fail_notes_and_restores() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryStart {
            attempt: 1,
            max_retries: 3,
            delay_ms: 0,
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: false,
            attempt: 1,
        },
    );
    assert_eq!(model.status.as_deref(), Some("Working"));
    assert!(
        model
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("retry failed")))
    );
}

#[test]
fn auto_retry_end_success_restores_without_fail_note() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryStart {
            attempt: 1,
            max_retries: 3,
            delay_ms: 0,
        },
    );
    let before = model.entries.len();
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: true,
            attempt: 1,
        },
    );
    assert_eq!(model.status.as_deref(), Some("Working"));
    assert_eq!(model.entries.len(), before);
    assert!(
        !model
            .entries
            .iter()
            .any(|e| matches!(e, UiEntry::ScrollNotice { text } if text.contains("retry failed")))
    );
}

#[test]
fn auto_retry_failures_aggregate_into_one_line() {
    use xylitol_plugin_sdk::lifecycle::XyEventError;

    let mut model = UiModel::new();
    model.begin_run("hi");
    for attempt in 1..=3 {
        apply_xy_event(
            &mut model,
            &XyEvent::AutoRetryEnd {
                success: false,
                attempt,
            },
        );
        apply_xy_event(
            &mut model,
            &XyEvent::Error(XyEventError::new("ProviderError", "boom")),
        );
        apply_xy_event(
            &mut model,
            &XyEvent::AgentStart {
                session_id: "s".into(),
                model: "fake".into(),
            },
        );
    }
    let notices: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::ScrollNotice { text } if text.contains("retry failed") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{:?}", model.entries);
    assert!(notices[0].contains("×3"), "{}", notices[0]);
    assert!(notices[0].contains("attempt 3"), "{}", notices[0]);

    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: true,
            attempt: 4,
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: false,
            attempt: 5,
        },
    );
    let notices: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::ScrollNotice { text } if text.contains("retry failed") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 2, "{:?}", model.entries);
    assert!(notices[1].contains("attempt 5"), "{}", notices[1]);

    model.begin_run("next");
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: false,
            attempt: 6,
        },
    );
    let notices: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::ScrollNotice { text } if text.contains("retry failed") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 3, "{:?}", model.entries);
    assert!(notices[2].contains("attempt 6"), "{}", notices[2]);
    assert!(!notices[2].contains('×'), "{}", notices[2]);

    apply_xy_event(
        &mut model,
        &XyEvent::AgentStart {
            session_id: "s".into(),
            model: "fake".into(),
        },
    );
    apply_xy_event(
        &mut model,
        &XyEvent::AutoRetryEnd {
            success: false,
            attempt: 7,
        },
    );
    let notices: Vec<&str> = model
        .entries
        .iter()
        .filter_map(|e| match e {
            UiEntry::ScrollNotice { text } if text.contains("retry failed") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 3, "{:?}", model.entries);
    assert!(notices[2].contains("attempt 7"), "{}", notices[2]);
    assert!(notices[2].contains("×2"), "{}", notices[2]);
}

#[test]
fn mcp_tool_shows_pretty_args_and_result() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionStart {
            id: "m1".into(),
            name: "mcp__lspz__get_diagnostics".into(),
            args: serde_json::json!({"uri": "file:///tmp/a.rs"}),
        },
    );
    let pending = model.entries.iter().find_map(|e| match e {
        UiEntry::Tool {
            id,
            args_preview,
            output,
            ..
        } if id == "m1" => Some((args_preview.clone(), output.clone())),
        _ => None,
    });
    let (preview, body) = pending.expect("mcp tool row");
    assert!(
        preview.is_empty(),
        "mcp header must omit args section (body owns args:): {preview:?}"
    );
    assert!(
        body.starts_with("args:\n") && body.contains("\"uri\": \"file:///tmp/a.rs\""),
        "pending body must show pretty args: {body}"
    );

    let raw = r#"{"content":[{"type":"text","text":"ok"}],"isError":false}"#;
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionUpdate {
            id: "m1".into(),
            output: raw.into(),
        },
    );
    let mid = model.entries.iter().find_map(|e| match e {
        UiEntry::Tool { id, output, .. } if id == "m1" => Some(output.clone()),
        _ => None,
    });
    let mid = mid.expect("mcp mid");
    assert!(
        !mid.contains("\"content\""),
        "streamed raw must not glue onto args: {mid}"
    );

    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionEnd {
            id: "m1".into(),
            name: "mcp__lspz__get_diagnostics".into(),
            result: raw.into(),
            details: None,
            is_error: false,
        },
    );
    let done = model.entries.iter().find_map(|e| match e {
        UiEntry::Tool {
            id, output, done, ..
        } if id == "m1" => Some((output.clone(), *done)),
        _ => None,
    });
    let (out, done) = done.expect("mcp done");
    assert!(done);
    assert!(out.contains("args:\n"), "{out}");
    assert!(out.contains("result:\n"), "{out}");
    assert!(out.contains("\"isError\": false"), "pretty result: {out}");
    assert!(out.contains('\n'), "result must be pretty multiline: {out}");
    let raw_hits = out.matches(r#"{"content""#).count();
    assert_eq!(
        raw_hits, 0,
        "minified result must not appear beside args: {out}"
    );
    assert_eq!(
        out.matches("result:").count(),
        1,
        "result section once: {out}"
    );
}

#[test]
fn mcp_end_rebuilds_even_if_buffer_was_polluted() {
    let mut model = UiModel::new();
    model.begin_run("hi");
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionStart {
            id: "m2".into(),
            name: "mcp__lspz__get_diagnostics".into(),
            args: serde_json::json!({}),
        },
    );
    for e in &mut model.entries {
        if let UiEntry::Tool { id, output, .. } = e
            && id == "m2"
        {
            output.push_str(r#"{"content":[{"type":"text","text":"x"}],"isError":false}"#);
        }
    }
    apply_xy_event(
        &mut model,
        &XyEvent::ToolExecutionEnd {
            id: "m2".into(),
            name: "mcp__lspz__get_diagnostics".into(),
            result: r#"{"content":[{"type":"text","text":"ok"}],"isError":false}"#.into(),
            details: None,
            is_error: false,
        },
    );
    let out = model.entries.iter().find_map(|e| match e {
        UiEntry::Tool { id, output, .. } if id == "m2" => Some(output.as_str()),
        _ => None,
    });
    let out = out.expect("m2");
    assert!(out.starts_with("args:\n{}"), "{out}");
    assert!(out.contains("result:\n"), "{out}");
    assert!(!out.contains("args:\n{}{"), "no glued minified: {out}");
    assert_eq!(out.matches("\"text\": \"ok\"").count(), 1, "{out}");
}

#[test]
fn tool_entry_captures_model_requested_timeout() {
    let mut model = UiModel::new();
    upsert_tool_entry(
        &mut model,
        "b1",
        "bash",
        &serde_json::json!({"command": "make", "timeout": 600}),
    );
    let UiEntry::Tool { timeout_secs, .. } = &model.entries[0] else {
        panic!("tool entry");
    };
    assert_eq!(*timeout_secs, Some(600));

    upsert_tool_entry(
        &mut model,
        "b2",
        "bash",
        &serde_json::json!({"command": "ls"}),
    );
    let UiEntry::Tool { timeout_secs, .. } = &model.entries[1] else {
        panic!("tool entry");
    };
    assert_eq!(*timeout_secs, None);

    upsert_tool_entry(
        &mut model,
        "r1",
        "read",
        &serde_json::json!({"file_path": "x", "timeout": 30}),
    );
    let UiEntry::Tool { timeout_secs, .. } = &model.entries[2] else {
        panic!("tool entry");
    };
    assert_eq!(*timeout_secs, None);

    upsert_tool_entry(
        &mut model,
        "g1",
        "grep",
        &serde_json::json!({"pattern": "x", "timeout": -5}),
    );
    let UiEntry::Tool { timeout_secs, .. } = &model.entries[3] else {
        panic!("tool entry");
    };
    assert_eq!(*timeout_secs, None);
}

#[test]
fn run_code_details_render_summary_and_nested_calls() {
    let mut entries = vec![UiEntry::Tool {
        id: "rc".into(),
        name: "run_code".into(),
        args_preview: "return 42".into(),
        args_full: String::new(),
        tool_path: None,
        write_content: None,
        display_diff: None,
        output: String::new(),
        is_error: false,
        done: false,
        timeout_secs: None,
    }];
    let details = serde_json::json!({
        "script_summary": "return 42",
        "elapsed_ms": 12,
        "truncated": false,
        "nested_calls": [
            {"name": "read", "args_preview": "Cargo.toml", "ok": true, "elapsed_ms": 3}
        ]
    });
    assert!(apply_tool_result_to_entries(
        &mut entries,
        "rc",
        "run_code",
        "42",
        Some(&details),
        false
    ));
    let output = match &entries[0] {
        UiEntry::Tool { output, .. } => output,
        other => panic!("expected tool entry, got {other:?}"),
    };
    assert!(output.contains("script: return 42"));
    assert!(output.contains("nested calls: 1"));
    assert!(output.contains("read(Cargo.toml) ok 3ms"));
    assert!(output.contains("42"));
}
