use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use fastrace::prelude::{Event, Span, SpanContext};
use tokio_util::sync::CancellationToken;

use xylitol_plugin_sdk::{
    AfterLlmResponseCtx, AfterStepCtx, AfterToolCtx, BeforeLlmRequestCtx, BeforeStepCtx,
    BeforeToolCtx, DecideContinueCtx, LoopChain, LoopControl, LoopMiddleware, LoopStage, LoopStep,
    ObsGate, ObsSessionContext, langfuse_observation_properties_from,
};

pub(crate) const LOOP_MIDDLEWARE_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const LOOP_MIDDLEWARE_CONTINUE_LIMIT: u32 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MiddlewareFault {
    pub(crate) id: String,
    pub(crate) stage: LoopStage,
    pub(crate) timed_out: bool,
}

impl MiddlewareFault {
    pub(crate) fn cancelled(id: String, stage: LoopStage) -> Self {
        Self {
            id,
            stage,
            timed_out: false,
        }
    }

    pub(crate) fn timed_out(id: String, stage: LoopStage) -> Self {
        Self {
            id,
            stage,
            timed_out: true,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        if self.timed_out {
            "LoopMiddlewareTimeout"
        } else {
            "Aborted"
        }
    }

    pub(crate) fn message(&self) -> String {
        if self.timed_out {
            format!(
                "loop middleware {} timed out after {:?} at {}",
                self.id,
                LOOP_MIDDLEWARE_TIMEOUT,
                self.stage.as_ref()
            )
        } else {
            format!(
                "loop middleware {} cancelled at {}",
                self.id,
                self.stage.as_ref()
            )
        }
    }
}

pub(crate) struct StageOutcome<C> {
    pub(crate) ctx: C,
    pub(crate) control: LoopControl,
    pub(crate) stopped_by: Option<String>,
}

struct StageCall<'a> {
    middleware: &'a Arc<dyn LoopMiddleware>,
    stage: LoopStage,
    cancel: &'a CancellationToken,
    parent: Option<SpanContext>,
    scope: xylitol_plugin_sdk::LoopScope,
    obs: &'a ObsSessionContext,
    gate: &'a ObsGate,
}

async fn call<C, F>(
    call: StageCall<'_>,
    before: String,
    fut: F,
    summarize: impl FnOnce(&C) -> String,
) -> Result<LoopStep<C>, MiddlewareFault>
where
    F: Future<Output = LoopStep<C>>,
{
    let id = call.middleware.id().to_string();
    let stage = call.stage;
    let order = call.middleware.order();
    let span = call.gate.provider_trace_active().then(|| {
        let parent = call.parent.unwrap_or_else(SpanContext::random);
        let id_attr = id.clone();
        let scope_attr = call.scope;
        let obs_attr = call.obs.clone();
        Span::root("loop.middleware", parent).with_properties(move || {
            let mut props = vec![
                ("loop.middleware.id".to_string(), id_attr),
                (
                    "loop.middleware.stage".to_string(),
                    stage.as_ref().to_string(),
                ),
                ("loop.middleware.order".to_string(), order.to_string()),
                (
                    "loop.middleware.scope".to_string(),
                    scope_attr.as_str().to_string(),
                ),
            ];
            props.extend(langfuse_observation_properties_from("span", &obs_attr));
            props
        })
    });

    let outcome = tokio::select! {
        biased;
        _ = call.cancel.cancelled() => Err(MiddlewareFault::cancelled(id.clone(), stage)),
        res = tokio::time::timeout(LOOP_MIDDLEWARE_TIMEOUT, fut) => match res {
            Ok(step) => Ok(step),
            Err(_) => Err(MiddlewareFault::timed_out(id.clone(), stage)),
        },
    };

    if let Some(span) = span {
        match &outcome {
            Ok(step) => {
                let after = summarize(&step.ctx);
                let changed = if after == before {
                    "none"
                } else {
                    after.as_str()
                };
                for (key, value) in &step.properties {
                    span.add_property(|| (key.clone(), value.clone()));
                }
                span.add_property(|| {
                    ("loop.middleware.control", step.control.as_str().to_string())
                });
                span.add_property(|| ("loop.middleware.changed", changed.to_string()));
                span.add_property(|| ("loop.middleware.outcome", "ok".to_string()));
            }
            Err(fault) => {
                span.add_property(|| ("loop.middleware.outcome", fault.kind().to_string()));
                span.add_event(Event::new("loop.middleware.fault").with_properties(|| {
                    vec![(
                        "loop.middleware.fault_kind".to_string(),
                        fault.kind().to_string(),
                    )]
                }));
            }
        }
        drop(span);
    }
    outcome
}

fn messages_fingerprint(messages: &[xylitol_plugin_sdk::AgentMessage]) -> String {
    let chars: usize = messages.iter().map(|m| m.text().chars().count()).sum();
    let tool_calls: usize = messages
        .iter()
        .map(|m| {
            m.content()
                .iter()
                .filter(|p| matches!(p, xylitol_plugin_sdk::AgentPart::ToolCall { .. }))
                .count()
        })
        .sum();
    format!("{}:{chars}:{tool_calls}", messages.len())
}

fn before_step_fingerprint(ctx: &BeforeStepCtx) -> String {
    let prompt = ctx.system_prompt.as_deref().map(str::len).unwrap_or(0);
    format!("{prompt}:{}", ctx.system_fragments.len())
}

fn before_llm_request_fingerprint(ctx: &BeforeLlmRequestCtx) -> String {
    let mut schemas: Vec<&str> = ctx.tool_schemas.iter().map(|s| s.name.as_str()).collect();
    schemas.sort_unstable();
    format!(
        "{}|{}|{}|{:?}|{:?}",
        messages_fingerprint(&ctx.messages),
        schemas.join(","),
        ctx.options.thinking_level,
        ctx.options.max_output_tokens,
        ctx.options.system_prompt.as_deref().map(str::len)
    )
}

fn after_llm_response_fingerprint(ctx: &AfterLlmResponseCtx) -> String {
    format!(
        "{}|{}",
        ctx.assistant.text().chars().count(),
        ctx.assistant
            .content()
            .iter()
            .filter(|p| matches!(p, xylitol_plugin_sdk::AgentPart::ToolCall { .. }))
            .count()
    )
}

fn before_tool_fingerprint(ctx: &BeforeToolCtx) -> String {
    format!(
        "{}|{}",
        ctx.tool_name,
        serde_json::to_string(&ctx.args).unwrap_or_default()
    )
}

fn after_tool_fingerprint(ctx: &AfterToolCtx) -> String {
    format!(
        "{}:{}:{:?}",
        ctx.parts
            .iter()
            .map(|p| match p {
                xylitol_plugin_sdk::AgentPart::Text { text } => text.chars().count(),
                _ => 1,
            })
            .sum::<usize>(),
        ctx.is_error,
        ctx.details.is_some()
    )
}

#[allow(clippy::too_many_arguments)]
async fn run_stage<C>(
    chain: &LoopChain,
    stage: LoopStage,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: C,
    fingerprint: impl Fn(&C) -> String,
    mut settle: impl FnMut(&mut C),
    invoke: impl for<'a> Fn(
        &'a Arc<dyn LoopMiddleware>,
        C,
    ) -> std::pin::Pin<Box<dyn Future<Output = LoopStep<C>> + Send + 'a>>,
) -> Result<StageOutcome<C>, MiddlewareFault> {
    let mut ctx = ctx;
    for mw in chain.stage(stage) {
        let before = fingerprint(&ctx);
        let step = call(
            StageCall {
                middleware: mw,
                stage,
                cancel,
                parent,
                scope: chain.scope,
                obs,
                gate,
            },
            before,
            invoke(mw, ctx),
            &fingerprint,
        )
        .await?;
        ctx = step.ctx;
        settle(&mut ctx);
        // @llmanspec:req:r2921#loop控制裁决
        if step.control != LoopControl::Continue {
            return Ok(StageOutcome {
                ctx,
                control: step.control,
                stopped_by: Some(mw.id().to_string()),
            });
        }
    }
    Ok(StageOutcome {
        ctx,
        control: LoopControl::Continue,
        stopped_by: None,
    })
}

pub(crate) async fn run_before_step(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: BeforeStepCtx,
) -> Result<StageOutcome<BeforeStepCtx>, MiddlewareFault> {
    run_stage(
        chain,
        LoopStage::BeforeStep,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        before_step_fingerprint,
        |_| {},
        |mw, ctx| Box::pin(mw.before_step(ctx)),
    )
    .await
}

pub(crate) async fn run_before_llm_request(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: BeforeLlmRequestCtx,
) -> Result<StageOutcome<BeforeLlmRequestCtx>, MiddlewareFault> {
    run_stage(
        chain,
        LoopStage::BeforeLlmRequest,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        before_llm_request_fingerprint,
        |_| {},
        |mw, ctx| Box::pin(mw.before_llm_request(ctx)),
    )
    .await
}

pub(crate) async fn run_after_llm_response(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: AfterLlmResponseCtx,
) -> Result<StageOutcome<AfterLlmResponseCtx>, MiddlewareFault> {
    run_stage(
        chain,
        LoopStage::AfterLlmResponse,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        after_llm_response_fingerprint,
        |_| {},
        |mw, ctx| Box::pin(mw.after_llm_response(ctx)),
    )
    .await
}

pub(crate) async fn run_before_tool(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: BeforeToolCtx,
) -> Result<StageOutcome<BeforeToolCtx>, MiddlewareFault> {
    let mut denied = ctx.deny_reason.clone();
    run_stage(
        chain,
        LoopStage::BeforeTool,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        before_tool_fingerprint,
        |ctx| {
            if denied.is_none() {
                denied = ctx.deny_reason.clone();
            }
            if let Some(reason) = &denied {
                ctx.deny_reason = Some(reason.clone());
            }
        },
        |mw, ctx| Box::pin(mw.before_tool(ctx)),
    )
    .await
}

pub(crate) async fn run_after_tool(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: AfterToolCtx,
) -> Result<StageOutcome<AfterToolCtx>, MiddlewareFault> {
    run_stage(
        chain,
        LoopStage::AfterTool,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        after_tool_fingerprint,
        |_| {},
        |mw, ctx| Box::pin(mw.after_tool(ctx)),
    )
    .await
}

pub(crate) async fn run_decide_continue(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    ctx: DecideContinueCtx,
) -> Result<StageOutcome<DecideContinueCtx>, MiddlewareFault> {
    run_stage(
        chain,
        LoopStage::DecideContinue,
        cancel,
        parent,
        obs,
        gate,
        ctx,
        |_ctx| String::new(),
        |_| {},
        |mw, ctx| Box::pin(mw.decide_continue(ctx)),
    )
    .await
}

pub(crate) async fn run_after_step(
    chain: &LoopChain,
    cancel: &CancellationToken,
    parent: Option<SpanContext>,
    obs: &ObsSessionContext,
    gate: &ObsGate,
    mut ctx: AfterStepCtx,
) -> Result<AfterStepCtx, MiddlewareFault> {
    for mw in chain.stage(LoopStage::AfterStep) {
        let step = call(
            StageCall {
                middleware: mw,
                stage: LoopStage::AfterStep,
                cancel,
                parent,
                scope: chain.scope,
                obs,
                gate,
            },
            String::new(),
            mw.after_step(ctx),
            |_ctx| String::new(),
        )
        .await?;
        // @llmanspec:req:r2921#loop控制裁决
        if step.control != LoopControl::Continue {
            log::warn!(
                target: "xylitol::react",
                "after_step middleware {} returned control={} (ignored; after_step is observe-only)",
                mw.id(),
                step.control.as_str()
            );
        }
        ctx = step.ctx;
    }
    Ok(ctx)
}

pub(crate) fn fragments_into_prompt(
    prompt: Option<String>,
    fragments: &[String],
) -> Option<String> {
    if fragments.is_empty() {
        return prompt;
    }
    let mut out = prompt.unwrap_or_default();
    for fragment in fragments {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(fragment);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments_merge_into_prompt() {
        assert_eq!(fragments_into_prompt(None, &[]), None);
        assert_eq!(
            fragments_into_prompt(Some("base".into()), &["extra".into()]),
            Some("base\n\nextra".to_string())
        );
        assert_eq!(
            fragments_into_prompt(None, &["a".into(), "b".into()]),
            Some("a\n\nb".to_string())
        );
    }

    #[test]
    fn fingerprints_track_message_and_schema_changes() {
        let ctx = BeforeLlmRequestCtx {
            step_index: 0,
            messages: vec![xylitol_plugin_sdk::AgentMessage::Llm(
                xylitol_plugin_sdk::XyLlmMessage::user("hi"),
            )],
            tool_schemas: Vec::new(),
            tool_catalog: Default::default(),
            options: xylitol_plugin_sdk::XyGenerateOptions::default(),
            todo: None,
            session_id: None,
        };
        let base = before_llm_request_fingerprint(&ctx);
        let mut changed = ctx.clone();
        changed.messages.push(xylitol_plugin_sdk::AgentMessage::Llm(
            xylitol_plugin_sdk::XyLlmMessage::user("more"),
        ));
        assert_ne!(base, before_llm_request_fingerprint(&changed));

        let mut schema_changed = ctx.clone();
        schema_changed
            .tool_schemas
            .push(xylitol_plugin_sdk::XyToolSchema {
                name: "read".into(),
                description: "d".into(),
                parameters: serde_json::json!({}),
            });
        assert_ne!(base, before_llm_request_fingerprint(&schema_changed));
    }

    struct StopAfterStep;

    #[async_trait::async_trait]
    impl LoopMiddleware for StopAfterStep {
        fn id(&self) -> &str {
            "stop-after-turn"
        }

        fn stages(&self) -> &'static [LoopStage] {
            &[LoopStage::AfterStep]
        }

        async fn after_step(&self, ctx: AfterStepCtx) -> LoopStep<AfterStepCtx> {
            LoopStep::stopped(ctx)
        }
    }

    #[tokio::test]
    async fn after_step_control_is_ignored() {
        let mut chain = LoopChain::default();
        chain.after_step.push(Arc::new(StopAfterStep));
        let cancel = CancellationToken::new();
        let out = run_after_step(
            &chain,
            &cancel,
            None,
            &ObsSessionContext::default(),
            &ObsGate::process(),
            AfterStepCtx {
                step_index: 3,
                continued_tools: true,
                history_len: 9,
                session_id: None,
            },
        )
        .await
        .expect("after_step");
        assert_eq!(out.step_index, 3);
        assert_eq!(out.history_len, 9);
    }

    #[test]
    fn fault_kinds_are_stable() {
        let timeout = MiddlewareFault::timed_out("x".into(), LoopStage::BeforeTool);
        assert_eq!(timeout.kind(), "LoopMiddlewareTimeout");
        assert!(timeout.message().contains("2s"));
        let cancelled = MiddlewareFault::cancelled("y".into(), LoopStage::AfterStep);
        assert_eq!(cancelled.kind(), "Aborted");
        assert!(cancelled.message().contains("after_step"));
    }

    struct SetDeny {
        id: &'static str,
        reason: &'static str,
    }

    #[async_trait::async_trait]
    impl LoopMiddleware for SetDeny {
        fn id(&self) -> &str {
            self.id
        }

        fn order(&self) -> i64 {
            10
        }

        fn stages(&self) -> &'static [LoopStage] {
            &[LoopStage::BeforeTool]
        }

        async fn before_tool(&self, mut ctx: BeforeToolCtx) -> LoopStep<BeforeToolCtx> {
            ctx.deny_reason = Some(self.reason.into());
            LoopStep::continued(ctx)
        }
    }

    struct ClearDeny;

    #[async_trait::async_trait]
    impl LoopMiddleware for ClearDeny {
        fn id(&self) -> &str {
            "clear-deny"
        }

        fn order(&self) -> i64 {
            30
        }

        fn stages(&self) -> &'static [LoopStage] {
            &[LoopStage::BeforeTool]
        }

        async fn before_tool(&self, mut ctx: BeforeToolCtx) -> LoopStep<BeforeToolCtx> {
            ctx.deny_reason = None;
            LoopStep::continued(ctx)
        }
    }

    struct ObserveDeny(Arc<std::sync::Mutex<Option<String>>>);

    #[async_trait::async_trait]
    impl LoopMiddleware for ObserveDeny {
        fn id(&self) -> &str {
            "observe-deny"
        }

        fn order(&self) -> i64 {
            20
        }

        fn stages(&self) -> &'static [LoopStage] {
            &[LoopStage::BeforeTool]
        }

        async fn before_tool(&self, ctx: BeforeToolCtx) -> LoopStep<BeforeToolCtx> {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = ctx.deny_reason.clone();
            LoopStep::continued(ctx)
        }
    }

    fn tool_ctx() -> BeforeToolCtx {
        BeforeToolCtx {
            step_index: 0,
            tool_call_id: "call-1".into(),
            tool_name: "write".into(),
            args: serde_json::json!({}),
            deny_reason: None,
        }
    }

    #[tokio::test]
    async fn deny_reason_is_locked_after_first_set() {
        let registry = xylitol_plugin_sdk::LoopMiddlewareRegistry::new();
        registry
            .register(Arc::new(SetDeny {
                id: "set-deny",
                reason: "first",
            }))
            .expect("set");
        let seen = Arc::new(std::sync::Mutex::new(None));
        registry
            .register(Arc::new(ObserveDeny(seen.clone())))
            .expect("observe");
        registry.register(Arc::new(ClearDeny)).expect("clear");
        let out = run_before_tool(
            &registry.snapshot(),
            &CancellationToken::new(),
            None,
            &ObsSessionContext::default(),
            &ObsGate::process(),
            tool_ctx(),
        )
        .await
        .expect("before_tool");
        assert_eq!(out.ctx.deny_reason.as_deref(), Some("first"));
        assert_eq!(
            seen.lock().unwrap_or_else(|e| e.into_inner()).as_deref(),
            Some("first"),
            "later middleware must still observe the locked reason"
        );
    }

    #[tokio::test]
    async fn deny_reason_cannot_be_overridden() {
        let registry = xylitol_plugin_sdk::LoopMiddlewareRegistry::new();
        registry
            .register(Arc::new(SetDeny {
                id: "set-first",
                reason: "first",
            }))
            .expect("first");
        registry
            .register(Arc::new(SetDeny {
                id: "set-second",
                reason: "second",
            }))
            .expect("second");
        let out = run_before_tool(
            &registry.snapshot(),
            &CancellationToken::new(),
            None,
            &ObsSessionContext::default(),
            &ObsGate::process(),
            tool_ctx(),
        )
        .await
        .expect("before_tool");
        assert_eq!(out.ctx.deny_reason.as_deref(), Some("first"));
    }

    #[tokio::test]
    async fn empty_before_tool_chain_keeps_no_denial() {
        let registry = xylitol_plugin_sdk::LoopMiddlewareRegistry::new();
        let out = run_before_tool(
            &registry.snapshot(),
            &CancellationToken::new(),
            None,
            &ObsSessionContext::default(),
            &ObsGate::process(),
            tool_ctx(),
        )
        .await
        .expect("before_tool");
        assert_eq!(out.ctx.deny_reason, None);
    }
}
