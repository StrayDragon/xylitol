//! `ui.surface` 账本状态：确定性 `state_text` 投影、乐观锁补丁、CAS 溢出与内置 `surface` 工具。

use crate::protocol::{
    ChecklistItem, SURFACE_EXT_CLOSE, SURFACE_EXT_PATCH, SURFACE_EXT_UPSERT,
    SURFACE_EXTENSION_NAMESPACE, SURFACE_EXTENSION_TYPE, SURFACE_INLINE_HTML_LIMIT,
    SURFACE_STATE_TEXT_MAX_BYTES, SurfaceAction, SurfaceBlock, SurfacePatchInput, SurfacePayload,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use xylitol_core::CoreEngine;
use xylitol_providers::compute_tool_schema_digest;
use xylitol_sdk::{
    AppendFactCommand, CAS_INLINE_THRESHOLD_BYTES, CURRENT_FACT_SCHEMA_VERSION, CasRef, CoreError,
    CorrelationId, Fact, FactId, FactStore, PayloadOrCas, SideEffectClass, StorageError, ThreadId,
    Tool, ToolDescriptor, ToolError, ToolExecContext, ToolExecOutput,
};

const DEFAULT_UPSERT_KIND: &str = "schema";
const SURFACE_TOOL_DESCRIPTION: &str = "创建、补丁或关闭当前 [[Thread]] 的声明式 Surface；action 为 upsert/patch/close。blocks 变化时服务端确定性重算 state_text，html 超过 48 KiB 自动落 CAS。";

/// 按 UTF-8 字符边界截断到不超过 `max_bytes`，保证任意输入都产出合法文本。
pub fn truncate_surface_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// 轨道 1 纯函数投影：`blocks` 与 `title` 的唯一确定性文本形态。
pub fn render_blocks_state_text(title: Option<&str>, blocks: &[SurfaceBlock]) -> String {
    let mut out = String::new();
    let mut push_line = |line: &str| {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    };
    if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
        push_line(title);
    }
    for block in blocks {
        match block {
            SurfaceBlock::Markdown { text } => push_line(text.trim_end()),
            SurfaceBlock::Kv { items } => {
                for (key, value) in items {
                    push_line(&format!("{key}: {value}"));
                }
            }
            SurfaceBlock::Checklist { items, .. } => {
                for ChecklistItem { text, checked, .. } in items {
                    let mark = if *checked { "x" } else { " " };
                    push_line(&format!("- [{mark}] {text}"));
                }
            }
            SurfaceBlock::Select {
                label, selected, ..
            } => {
                let value = selected.as_deref().unwrap_or_default();
                push_line(&format!("{label}: {value}"));
            }
            SurfaceBlock::Input { label, value, .. } => {
                push_line(&format!("{label}: {value}"));
            }
            SurfaceBlock::Table { headers, rows } => {
                if !headers.is_empty() {
                    push_line(&headers.join(" | "));
                }
                for row in rows {
                    push_line(&row.join(" | "));
                }
            }
        }
    }
    truncate_surface_text(&out, SURFACE_STATE_TEXT_MAX_BYTES)
}

/// 从账本折叠指定 Surface 的最新活跃状态；`close` 记录使结果回到 `None`。
pub async fn load_latest_surface(
    store: &Arc<dyn FactStore>,
    thread_id: &ThreadId,
    surface_id: &str,
) -> Result<Option<SurfacePayload>, String> {
    let mut latest: Option<SurfacePayload> = None;
    let mut after_seq = 0u64;
    loop {
        let rows = store
            .read_thread_facts(thread_id, after_seq, 4_096)
            .await
            .map_err(|err| err.to_string())?;
        let fetched = rows.len();
        if fetched == 0 {
            break;
        }
        let mut max_seq = after_seq;
        for row in rows {
            max_seq = max_seq.max(row.thread_seq);
            let Ok(fact) = serde_json::from_value::<Fact>(row.payload_json) else {
                continue;
            };
            let Fact::ExtensionFact {
                namespace,
                ext_type,
                data,
                ..
            } = fact
            else {
                continue;
            };
            if namespace != SURFACE_EXTENSION_NAMESPACE {
                continue;
            }
            let Some(id) = data.get("surface_id").and_then(Value::as_str) else {
                continue;
            };
            if id != surface_id {
                continue;
            }
            match ext_type.as_str() {
                SURFACE_EXT_CLOSE => latest = None,
                SURFACE_EXTENSION_TYPE | SURFACE_EXT_UPSERT | SURFACE_EXT_PATCH => {
                    if let Ok(payload) = serde_json::from_value::<SurfacePayload>(data) {
                        latest = Some(payload);
                    }
                }
                _ => {}
            }
        }
        if max_seq <= after_seq || fetched < 4_096 {
            break;
        }
        after_seq = max_seq;
    }
    Ok(latest)
}

/// 写入一条 `ui.surface` 扩展事实；`state_text` 必填，超出内联上限的 HTML 先落 CAS 并登记 `cas_refs`。
pub async fn commit_surface_fact(
    engine: &CoreEngine,
    thread_id: &ThreadId,
    mut payload: SurfacePayload,
    ext_type: &str,
) -> Result<SurfacePayload, String> {
    if payload.surface_id.trim().is_empty() {
        return Err("invalid: surface_id must not be empty".into());
    }
    if !matches!(
        ext_type,
        SURFACE_EXTENSION_TYPE | SURFACE_EXT_UPSERT | SURFACE_EXT_PATCH | SURFACE_EXT_CLOSE
    ) {
        return Err(format!(
            "invalid: unsupported surface ext_type `{ext_type}`"
        ));
    }

    let mut cas_refs: Vec<CasRef> = Vec::new();
    if ext_type == SURFACE_EXT_CLOSE {
        payload.state_text.clear();
        payload.fallback_text.clear();
    } else {
        if payload.state_text.trim().is_empty() {
            return Err("invalid: surface state_text must not be empty".into());
        }
        payload.state_text =
            truncate_surface_text(&payload.state_text, SURFACE_STATE_TEXT_MAX_BYTES);
        if let Some(PayloadOrCas::Inline { text }) = payload.html.clone()
            && text.len() > SURFACE_INLINE_HTML_LIMIT
        {
            let cas_ref = engine
                .cas()
                .put_bytes(text.as_bytes(), "text/html")
                .await
                .map_err(|err| format!("surface html cas spill failed: {err}"))?;
            payload.html = Some(PayloadOrCas::Cas(cas_ref));
        }
        if let Some(PayloadOrCas::Cas(cas_ref)) = &payload.html
            && !cas_refs
                .iter()
                .any(|existing| existing.blake3 == cas_ref.blake3)
        {
            cas_refs.push(cas_ref.clone());
        }
    }

    let data = if ext_type == SURFACE_EXT_CLOSE {
        json!({
            "surface_id": payload.surface_id,
            "revision": payload.revision,
            "state_text": "",
            "closed": true,
            "updated_by": payload.updated_by,
        })
    } else {
        serde_json::to_value(&payload).map_err(|err| format!("serialize surface: {err}"))?
    };
    let fact = Fact::ExtensionFact {
        namespace: SURFACE_EXTENSION_NAMESPACE.into(),
        ext_type: ext_type.into(),
        critical: false,
        cas_refs,
        data,
    };

    let mut last_conflict = String::new();
    for attempt in 0..3 {
        let latest = engine
            .store()
            .get_thread(thread_id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("thread {thread_id} not found"))?;
        let command = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", uuid::Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_{}", uuid::Uuid::now_v7())),
            idempotency_key: None,
            created_at_ms: system_now_ms(),
            payload: fact.clone(),
        };
        match engine.commit_fact(command).await {
            Ok(_) => return Ok(payload),
            Err(CoreError::Storage(StorageError::ConcurrencyConflict { .. })) if attempt < 2 => {
                last_conflict = "concurrency conflict".into();
                continue;
            }
            Err(err) => return Err(format!("commit surface fact failed: {err}")),
        }
    }
    Err(format!(
        "commit surface fact failed after retries: {last_conflict}"
    ))
}

/// 校验乐观锁后应用一次静默补丁并递增 `revision`；绝不触发 LLM 轮次。
pub async fn apply_surface_patch(
    engine: &CoreEngine,
    thread_id: &ThreadId,
    surface_id: &str,
    expected_revision: u64,
    patch: SurfacePatchInput,
    updated_by: &str,
) -> Result<SurfacePayload, String> {
    let mut payload = load_latest_surface(engine.store(), thread_id, surface_id)
        .await?
        .ok_or_else(|| format!("not_found: surface `{surface_id}` not found"))?;
    if payload.revision != expected_revision {
        return Err(format!(
            "conflict: surface `{surface_id}` revision mismatch (expected {expected_revision}, current {})",
            payload.revision
        ));
    }
    let mut track1_changed = false;
    match patch {
        SurfacePatchInput::ToggleChecklist {
            block_id,
            item_id,
            checked,
        } => {
            let block = payload
                .blocks
                .iter_mut()
                .find_map(|block| match block {
                    SurfaceBlock::Checklist { id, items } if *id == block_id => Some(items),
                    _ => None,
                })
                .ok_or_else(|| format!("invalid: checklist block `{block_id}` not found"))?;
            let item = block
                .iter_mut()
                .find(|item| item.id == item_id)
                .ok_or_else(|| format!("invalid: checklist item `{item_id}` not found"))?;
            item.checked = checked;
            track1_changed = true;
        }
        SurfacePatchInput::SetSelect { block_id, value } => {
            let select = payload
                .blocks
                .iter_mut()
                .find_map(|block| match block {
                    SurfaceBlock::Select { id, selected, .. } if *id == block_id => Some(selected),
                    _ => None,
                })
                .ok_or_else(|| format!("invalid: select block `{block_id}` not found"))?;
            *select = Some(value);
            track1_changed = true;
        }
        SurfacePatchInput::SetInput { block_id, value } => {
            let input = payload
                .blocks
                .iter_mut()
                .find_map(|block| match block {
                    SurfaceBlock::Input { id, value, .. } if *id == block_id => Some(value),
                    _ => None,
                })
                .ok_or_else(|| format!("invalid: input block `{block_id}` not found"))?;
            *input = value;
            track1_changed = true;
        }
        SurfacePatchInput::Raw {
            data_patch,
            state_text,
        } => {
            if !data_patch.is_null() {
                if let (Some(target), Some(source)) =
                    (payload.data.as_object_mut(), data_patch.as_object())
                {
                    for (key, value) in source {
                        target.insert(key.clone(), value.clone());
                    }
                } else {
                    payload.data = data_patch;
                }
            }
            if let Some(text) = state_text
                && !text.trim().is_empty()
            {
                payload.state_text = truncate_surface_text(&text, SURFACE_STATE_TEXT_MAX_BYTES);
            }
            if payload.state_text.trim().is_empty() {
                return Err("invalid: raw surface patch requires non-empty state_text".into());
            }
        }
    }
    if track1_changed {
        payload.state_text = render_blocks_state_text(payload.title.as_deref(), &payload.blocks);
        if payload.state_text.trim().is_empty() {
            return Err("invalid: surface state_text must not be empty".into());
        }
    }
    payload.revision = payload.revision.saturating_add(1);
    payload.updated_by = Some(updated_by.to_owned());
    commit_surface_fact(engine, thread_id, payload, SURFACE_EXT_PATCH).await
}

/// 内置 `surface` 工具：只写当前 `[[Thread]]` 的 `ui.surface` 扩展事实，不直接驱动模型轮次。
pub struct SurfaceTool {
    descriptor: ToolDescriptor,
    engine: Arc<CoreEngine>,
}

impl SurfaceTool {
    /// 构造 `wire_name = "surface"` 的内置工具。
    pub fn new(engine: Arc<CoreEngine>) -> Self {
        let description = SURFACE_TOOL_DESCRIPTION;
        let json_schema = json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": { "type": "string", "enum": ["upsert", "patch", "close"] },
                "surface_id": { "type": "string" },
                "kind": { "type": "string" },
                "title": { "type": "string" },
                "state_text": { "type": "string" },
                "fallback_text": { "type": "string" },
                "revision": { "type": "integer", "minimum": 0 },
                "expected_revision": { "type": "integer", "minimum": 0 },
                "blocks": {
                    "type": "array",
                    "items": {
                        "anyOf": [
                            {
                                "type": "object",
                                "required": ["type", "text"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["markdown"] },
                                    "text": { "type": "string" }
                                }
                            },
                            {
                                "type": "object",
                                "required": ["type", "items"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["kv"] },
                                    "items": {
                                        "type": "array",
                                        "items": {
                                            "type": "array",
                                            "items": { "type": "string" },
                                            "minItems": 2,
                                            "maxItems": 2
                                        }
                                    }
                                }
                            },
                            {
                                "type": "object",
                                "required": ["type", "id", "items"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["checklist"] },
                                    "id": { "type": "string" },
                                    "items": {
                                        "type": "array",
                                        "items": {
                                            "type": "object",
                                            "required": ["id", "text"],
                                            "properties": {
                                                "id": { "type": "string" },
                                                "text": { "type": "string" },
                                                "checked": { "type": "boolean" }
                                            }
                                        }
                                    }
                                }
                            },
                            {
                                "type": "object",
                                "required": ["type", "id", "label", "options"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["select"] },
                                    "id": { "type": "string" },
                                    "label": { "type": "string" },
                                    "options": {
                                        "type": "array",
                                        "items": {
                                            "type": "object",
                                            "required": ["value", "label"],
                                            "properties": {
                                                "value": { "type": "string" },
                                                "label": { "type": "string" }
                                            }
                                        }
                                    },
                                    "selected": { "type": "string" }
                                }
                            },
                            {
                                "type": "object",
                                "required": ["type", "id", "label", "value"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["input"] },
                                    "id": { "type": "string" },
                                    "label": { "type": "string" },
                                    "value": { "type": "string" },
                                    "placeholder": { "type": "string" }
                                }
                            },
                            {
                                "type": "object",
                                "required": ["type", "headers", "rows"],
                                "properties": {
                                    "type": { "type": "string", "enum": ["table"] },
                                    "headers": {
                                        "type": "array",
                                        "items": { "type": "string" }
                                    },
                                    "rows": {
                                        "type": "array",
                                        "items": {
                                            "type": "array",
                                            "items": { "type": "string" }
                                        }
                                    }
                                }
                            }
                        ]
                    }
                },
                "actions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["id", "label"],
                        "properties": {
                            "id": { "type": "string" },
                            "label": { "type": "string" },
                            "style": { "type": "string" },
                            "prompt": { "type": "string" }
                        }
                    }
                },
                "html": {},
                "data": {},
                "patch": {
                    "anyOf": [
                        {
                            "type": "object",
                            "required": ["type", "block_id", "item_id", "checked"],
                            "properties": {
                                "type": { "type": "string", "enum": ["toggle_checklist"] },
                                "block_id": { "type": "string" },
                                "item_id": { "type": "string" },
                                "checked": { "type": "boolean" }
                            }
                        },
                        {
                            "type": "object",
                            "required": ["type", "block_id", "value"],
                            "properties": {
                                "type": { "type": "string", "enum": ["set_select"] },
                                "block_id": { "type": "string" },
                                "value": { "type": "string" }
                            }
                        },
                        {
                            "type": "object",
                            "required": ["type", "block_id", "value"],
                            "properties": {
                                "type": { "type": "string", "enum": ["set_input"] },
                                "block_id": { "type": "string" },
                                "value": { "type": "string" }
                            }
                        },
                        {
                            "type": "object",
                            "required": ["type"],
                            "properties": {
                                "type": { "type": "string", "enum": ["raw"] },
                                "data_patch": {},
                                "state_text": { "type": "string" }
                            }
                        }
                    ]
                }
            }
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "xylitol.builtin.surface".into(),
                wire_name: "surface".into(),
                version: "1.0.0".into(),
                schema_digest: compute_tool_schema_digest(description, &json_schema),
                description: description.into(),
                json_schema,
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: false,
            },
            engine,
        }
    }

    async fn run_action(
        &self,
        ctx: &ToolExecContext,
        arguments: Value,
    ) -> Result<Value, ToolError> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| ToolError::InvalidArguments("missing `action`".into()))?;
        let updated_by = arguments
            .get("updated_by")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        match action {
            "upsert" => {
                let base = arguments
                    .get("payload")
                    .cloned()
                    .unwrap_or_else(|| arguments.clone());
                let parsed: SurfaceUpsertArgs = serde_json::from_value(base).map_err(|err| {
                    ToolError::InvalidArguments(format!("invalid surface upsert payload: {err}"))
                })?;
                let mut state_text = parsed.state_text;
                if !parsed.blocks.is_empty() {
                    state_text = render_blocks_state_text(parsed.title.as_deref(), &parsed.blocks);
                }
                if state_text.trim().is_empty() && !parsed.fallback_text.trim().is_empty() {
                    state_text = parsed.fallback_text.clone();
                }
                if state_text.trim().is_empty() {
                    return Err(ToolError::InvalidArguments(
                        "surface upsert requires non-empty state_text or blocks".into(),
                    ));
                }
                let mut fallback_text = parsed.fallback_text;
                if fallback_text.trim().is_empty() {
                    fallback_text = state_text.clone();
                }
                let html = match parsed.html {
                    Some(Value::String(text)) => Some(PayloadOrCas::Inline { text }),
                    Some(value) if !value.is_null() => Some(
                        serde_json::from_value::<PayloadOrCas>(value).map_err(|err| {
                            ToolError::InvalidArguments(format!("invalid surface html: {err}"))
                        })?,
                    ),
                    _ => None,
                };
                let current =
                    load_latest_surface(self.engine.store(), &ctx.thread_id, &parsed.surface_id)
                        .await
                        .map_err(ToolError::Execution)?;
                let next_min = current
                    .map(|payload| payload.revision.saturating_add(1))
                    .unwrap_or(1);
                let revision = parsed.revision.unwrap_or(next_min).max(next_min);
                let payload = SurfacePayload {
                    surface_id: parsed.surface_id,
                    kind: parsed.kind,
                    schema_version: parsed.schema_version,
                    revision,
                    title: parsed.title,
                    state_text,
                    fallback_text,
                    blocks: parsed.blocks,
                    actions: parsed.actions,
                    html,
                    data: parsed.data,
                    updated_by: Some(
                        updated_by
                            .or(parsed.updated_by)
                            .unwrap_or_else(|| "agent".into()),
                    ),
                };
                let committed =
                    commit_surface_fact(&self.engine, &ctx.thread_id, payload, SURFACE_EXT_UPSERT)
                        .await
                        .map_err(ToolError::Execution)?;
                serde_json::to_value(committed).map_err(|err| ToolError::Execution(err.to_string()))
            }
            "patch" => {
                let surface_id = arguments
                    .get("surface_id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| ToolError::InvalidArguments("missing `surface_id`".into()))?
                    .to_owned();
                let expected_revision = arguments
                    .get("expected_revision")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let patch: SurfacePatchInput = serde_json::from_value(
                    arguments
                        .get("patch")
                        .cloned()
                        .ok_or_else(|| ToolError::InvalidArguments("missing `patch`".into()))?,
                )
                .map_err(|err| ToolError::InvalidArguments(format!("invalid patch: {err}")))?;
                let committed = apply_surface_patch(
                    &self.engine,
                    &ctx.thread_id,
                    &surface_id,
                    expected_revision,
                    patch,
                    updated_by.as_deref().unwrap_or("agent"),
                )
                .await
                .map_err(ToolError::Execution)?;
                serde_json::to_value(committed).map_err(|err| ToolError::Execution(err.to_string()))
            }
            "close" => {
                let surface_id = arguments
                    .get("surface_id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| ToolError::InvalidArguments("missing `surface_id`".into()))?
                    .to_owned();
                let current = load_latest_surface(self.engine.store(), &ctx.thread_id, &surface_id)
                    .await
                    .map_err(ToolError::Execution)?;
                let revision = current
                    .map(|payload| payload.revision.saturating_add(1))
                    .unwrap_or(1);
                let payload = SurfacePayload {
                    surface_id,
                    kind: DEFAULT_UPSERT_KIND.into(),
                    schema_version: 1,
                    revision,
                    title: None,
                    state_text: String::new(),
                    fallback_text: String::new(),
                    blocks: Vec::new(),
                    actions: Vec::new(),
                    html: None,
                    data: Value::Null,
                    updated_by: Some(updated_by.unwrap_or_else(|| "agent".into())),
                };
                let committed =
                    commit_surface_fact(&self.engine, &ctx.thread_id, payload, SURFACE_EXT_CLOSE)
                        .await
                        .map_err(ToolError::Execution)?;
                serde_json::to_value(committed).map_err(|err| ToolError::Execution(err.to_string()))
            }
            other => Err(ToolError::InvalidArguments(format!(
                "unsupported surface action `{other}`"
            ))),
        }
    }
}

#[async_trait]
impl Tool for SurfaceTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let value = self.run_action(&ctx, arguments).await?;
        let text =
            serde_json::to_string(&value).map_err(|err| ToolError::Execution(err.to_string()))?;
        let output = if text.len() > CAS_INLINE_THRESHOLD_BYTES {
            let cas_ref = ctx
                .cas
                .put_bytes(text.as_bytes(), "application/json")
                .await
                .map_err(|err| ToolError::Execution(err.to_string()))?;
            PayloadOrCas::Cas(cas_ref)
        } else {
            PayloadOrCas::try_inline(text).map_err(|err| ToolError::Execution(err.to_string()))?
        };
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output,
            exit_code: Some(0),
        })
    }
}

#[derive(Deserialize)]
struct SurfaceUpsertArgs {
    surface_id: String,
    #[serde(default = "default_upsert_kind")]
    kind: String,
    #[serde(default)]
    revision: Option<u64>,
    #[serde(default = "default_surface_schema_version")]
    schema_version: u32,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    state_text: String,
    #[serde(default)]
    fallback_text: String,
    #[serde(default)]
    blocks: Vec<SurfaceBlock>,
    #[serde(default)]
    actions: Vec<SurfaceAction>,
    #[serde(default)]
    html: Option<Value>,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    updated_by: Option<String>,
}

fn default_upsert_kind() -> String {
    DEFAULT_UPSERT_KIND.into()
}

fn default_surface_schema_version() -> u32 {
    1
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}
