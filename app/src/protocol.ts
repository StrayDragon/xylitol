// ~keep
// 与 crates/xylitol-sdk 与 crates/xylitol-host/src/protocol.rs 一一对应的客户端中立类型镜像。

export type ThreadStatus =
  | "idle"
  | "running"
  | "waiting_decision"
  | "needs_recovery"
  | "budget_exhausted"
  | "archived";

export type McpServerPhase = "connecting" | "ready" | "needs_auth" | "failed" | "disabled";

export interface McpServerStatus {
  server_id: string;
  phase: McpServerPhase;
  tool_count: number;
  generation: number;
  last_error?: string | null;
}

export type PrincipalRole = "viewer" | "participant" | "editor" | "admin";

export type PrincipalScope =
  | { kind: "all" }
  | { kind: "session"; session_id: string }
  | { kind: "thread"; thread_id: string };

export interface Principal {
  actor_id: string;
  role: PrincipalRole;
  scope?: PrincipalScope;
  invite_id?: string | null;
}

export interface AuthExchangeResponse {
  principal: Principal;
  scope?: PrincipalScope;
  ws_path: string;
  rpc_path: string;
}

export interface PresenceEntry {
  client_id: string;
  client_kind: string;
  actor_id?: string;
  role?: PrincipalRole;
  thread_id?: string;
}

export interface ProjectSummary {
  name: string;
  root: string;
}

export interface SessionView {
  session_id: string;
  primary_thread_id: string;
  thread_ids: string[];
  project_root: string;
  title?: string | null;
}

export interface ThreadProjection {
  thread_id: string;
  session_id?: string | null;
  project_root: string;
  worktree_path?: string | null;
  status: ThreadStatus;
  head_thread_seq: number;
  active_epoch_id?: string | null;
  total_input_tokens: number;
  total_output_tokens: number;
  total_cached_tokens: number;
  total_cost_micros: number;
  title?: string | null;
}

export interface ThreadSummary {
  thread_id: string;
  session_id?: string | null;
  project_root: string;
  parent_thread_id?: string | null;
  status: ThreadStatus;
  head_thread_seq: number;
  active_model_id?: string | null;
  title?: string | null;
  updated_at_ms: number;
}

export interface ListThreadsResponse {
  threads: ThreadSummary[];
}

export interface CreateThreadRequest {
  project_root: string;
  worktree_path?: string | null;
  session_id?: string | null;
  parent_thread_id?: string | null;
  fork_at_seq?: number | null;
  title?: string | null;
  initial_goal?: string | null;
  model_id?: string | null;
  profile_name?: string | null;
}

export interface CasRef {
  blake3: string;
  byte_len: number;
  preview: string;
  content_type: string;
  truncated: boolean;
}

export interface ModelModalities {
  image: boolean;
  pdf: boolean;
  audio: boolean;
  video: boolean;
}

export interface ModelCatalogView {
  model_id: string;
  display_name?: string | null;
  provider_name?: string | null;
  profile_name: string;
  context_window?: number | null;
  max_output_tokens?: number | null;
  reasoning_levels: string[];
  available: boolean;
  unavailable_reason?: string | null;
  matches_active_tool_manifest?: boolean | null;
  modalities: ModelModalities;
}

export interface ListModelsResponse {
  default_model_id: string;
  active_reasoning_effort?: string | null;
  profiles: string[];
  models: ModelCatalogView[];
}

export type SwitchMode = "auto" | "in_place" | "handoff" | "fork";

export interface SwitchModelRequest {
  thread_id: string;
  model_id: string;
  profile_name?: string | null;
  reasoning_effort?: string | null;
  mode?: SwitchMode | null;
  dry_run?: boolean;
}

export interface SwitchModelResponse {
  thread_id: string;
  forked_thread_id?: string | null;
  previous_model_id: string;
  target_model_id: string;
  profile_name: string;
  reasoning_effort?: string | null;
  active_reasoning_effort?: string | null;
  recommended_mode: string;
  resolved_mode: string;
  dry_run: boolean;
  applied_immediately: boolean;
  effective_at: string;
  tool_manifest_changed: boolean;
  cold_cache_est_tokens: number;
}

export interface CompactEpochResponse {
  closed_epoch_id: string;
  new_epoch_id: string;
  tokens_before: number;
  tokens_after: number;
  tokens_approximate: boolean;
  ratio: number;
  retained_user_turns: number;
  summary_preview: string;
  summary_truncated: boolean;
  usage: CompactionTokenUsage;
  plugin_id: string;
  plugin_version: string;
  handoff_cas_ref?: string | null;
  audit_cas_ref?: string | null;
}

export interface CompactionTokenUsage {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens?: number;
  cache_write_tokens?: number;
  cost_micros?: number;
}

export interface ProjectFileEntry {
  path: string;
  truncated?: boolean;
}

export interface ListProjectFilesRequest {
  thread_id?: string | null;
  project_root?: string | null;
  query?: string | null;
  limit?: number | null;
}

export interface SkillSummary {
  name: string;
  description: string;
  path: string;
}

export interface ListSkillsResponse {
  skills: SkillSummary[];
}

export interface ReadCasBlobResponse {
  blake3: string;
  content: string;
  is_utf8: boolean;
  byte_len: number;
  offset: number;
  truncated: boolean;
}

export interface PutCasBlobRequest {
  data_base64?: string;
  local_path?: string;
  content_type: string;
  filename?: string | null;
}

export interface PutCasBlobResponse {
  cas_ref: CasRef;
}

export interface VerificationEvidence {
  id: string;
  command_or_source: string;
  summary: string;
  status: { state: "valid" } | { state: "invalidated"; by_fact_id: string; reason: string };
}

export interface RollupDecision {
  id: string;
  title: string;
  rationale: string;
}

export interface EpochRollup {
  goal: string;
  progress: Array<{ id: string; summary: string; status: string }>;
  decisions: RollupDecision[];
  verifications: VerificationEvidence[];
  open_questions: string[];
  extensions?: Record<string, unknown>;
}

export interface ContextEpochProjection {
  epoch_id: string;
  thread_id: string;
  epoch_index: number;
  model_id: string;
  start_seq: number;
  end_seq?: number | null;
  status: string;
  rollup: EpochRollup;
  handoff_cas_hash?: string | null;
}

export interface PendingDecisionProjection {
  decision_token: string;
  thread_id: string;
  tool_call_id?: string | null;
  request_fact_id: string;
  correlation_id: string;
  policy_hash: string;
  request_kind: string;
  request_summary: Record<string, unknown>;
  status: string;
  expires_at_ms: number;
  created_at_ms: number;
}

export interface AttachThreadResponse {
  thread: ThreadProjection;
  active_epoch?: ContextEpochProjection | null;
  pending_decisions: PendingDecisionProjection[];
  active_reasoning_effort?: string | null;
}

export interface ResourceMeter {
  total_input_tokens: number;
  total_output_tokens: number;
  total_cached_tokens: number;
  total_cost_micros: number;
  active_context_tokens_est: number;
  context_window_limit?: number | null;
  elapsed_ms: number;
}

export type PayloadOrCas =
  | { storage: "inline"; text: string }
  | { storage: "cas"; blake3: string; byte_len: number; preview: string; content_type: string; truncated: boolean };

export type RecoveryResolution =
  | { action: "mark_completed"; summary: string }
  | { action: "mark_aborted" }
  | { action: "replan_after_verify" };

export type DecisionOutcome =
  | { status: "approved"; grant?: unknown }
  | { status: "denied" }
  | { status: "expired" }
  | { status: "invalidated"; reason: unknown }
  | { status: "recovery_resolved"; resolution: RecoveryResolution };

export interface TaskHeartbeat {
  kind: "task_heartbeat";
  thread_id: string;
  correlation_id: string;
  phase: string;
  elapsed_ms: number;
  rss_bytes?: number | null;
}

export interface ReasoningDelta {
  kind: "reasoning_delta";
  thread_id: string;
  correlation_id: string;
  step_index: number;
  delta: string;
}

export type SideEffectClass = "read_only" | "project_write" | "external_side_effect";

export type AbortReason =
  | "cancelled"
  | "decision_denied"
  | "decision_expired"
  | "decision_invalidated"
  | "timeout"
  | "driver_error"
  | "crash_recovery_aborted";

export type FinishReason =
  | { reason: "stop" }
  | { reason: "tool_use" }
  | { reason: "length" }
  | { reason: "content_filter" }
  | { reason: "other"; detail: string };

export type EpochOpenReason =
  | "initial"
  | "model_or_config_switch"
  | "tool_manifest_changed"
  | "compacted"
  | "idle_cache_refresh";

export type RewindScope =
  | { mode: "full_project" }
  | { mode: "selected_paths"; paths: string[] };

export interface SnapshotAnchor {
  backend: string;
  object_ref: string;
  [key: string]: unknown;
}

export interface NestedCallAuditEntry {
  call_index?: number;
  wire_name: string;
  ok?: boolean;
  is_error?: boolean;
  duration_ms?: number;
  [key: string]: unknown;
}

export interface DebugLlmTraceData {
  epoch_id?: string;
  step_index?: number;
  attempt?: number;
  model_id?: string;
  provider_id?: string;
  duration_ms?: number;
  reasoning_effort?: string | null;
  ok?: boolean;
  error?: string | null;
  finish_reason?: string | null;
  usage?: unknown;
  prefix_digest?: string;
  request_cas?: CasRef | null;
  wire_request_cas?: CasRef | null;
}

export type FactPayload =
  | {
      kind: "thread_created";
      project_root: string;
      worktree_path?: string | null;
      parent_thread_id?: string | null;
      fork_at_seq?: number | null;
      session_id?: string | null;
      title?: string | null;
    }
  | { kind: "user_input_accepted"; content: PayloadOrCas; attachments?: CasRef[]; source: string }
  | { kind: "turn_started"; initial_checkpoint_id?: string | null }
  | { kind: "step_started"; step_index: number; epoch_id: string }
  | {
      kind: "llm_call_committed";
      step_index?: number;
      epoch_id?: string;
      assistant_text: PayloadOrCas;
      model_id: string;
      reasoning?: PayloadOrCas | null;
      tool_calls?: Array<{ tool_call_id: string; wire_name: string; arguments: PayloadOrCas }>;
      usage?: unknown;
      reasoning_effort?: string | null;
      finish_reason?: FinishReason | string | null;
    }
  | {
      kind: "tool_call_planned";
      step_index?: number;
      tool_call_id: string;
      wire_name: string;
      plugin_id?: string;
      tool_version?: string;
      side_effect?: SideEffectClass | string;
      idempotent_hint?: boolean;
      arguments: PayloadOrCas;
    }
  | {
      kind: "tool_call_completed";
      tool_call_id: string;
      wire_name: string;
      is_error: boolean;
      output: PayloadOrCas;
      exit_code?: number | null;
      duration_ms?: number;
      recovered?: boolean;
    }
  | {
      kind: "tool_call_aborted";
      tool_call_id: string;
      wire_name: string;
      reason: AbortReason | string;
      partial_output?: PayloadOrCas | null;
      duration_ms?: number;
    }
  | {
      kind: "tool_call_indeterminate";
      tool_call_id: string;
      original_planned_fact_id: string;
      inspect_summary: string;
      recovery_checkpoint_id?: string | null;
    }
  | {
      kind: "decision_requested";
      decision_token: string;
      tool_call_id?: string | null;
      request_kind: string;
      policy_hash: string;
      expires_at_ms: number;
      summary: Record<string, unknown>;
    }
  | {
      kind: "decision_resolved";
      decision_token: string;
      tool_call_id?: string | null;
      outcome: DecisionOutcome;
      actor?: string | null;
      reason?: string | null;
    }
  | { kind: "step_completed"; step_index: number; has_more_work: boolean }
  | { kind: "turn_completed"; total_steps: number; final_checkpoint_id?: string | null }
  | { kind: "turn_cancelled"; reason: string; final_checkpoint_id?: string | null }
  | {
      kind: "checkpoint_recorded";
      checkpoint_id: string;
      anchor: SnapshotAnchor;
      reason: string;
    }
  | {
      kind: "project_rewound";
      from_checkpoint_id: string;
      to_checkpoint_id: string;
      scope: RewindScope;
      invalidated_verification_ids: string[];
      diff_summary: Record<string, unknown>;
    }
  | { kind: "budget_exhausted"; meter: ResourceMeter; reason?: unknown }
  | {
      kind: "context_epoch_opened";
      epoch_id: string;
      epoch_index: number;
      model_id: string;
      start_seq: number;
      rollup: EpochRollup;
      handoff_cas_ref?: CasRef | null;
      open_reason?: EpochOpenReason | string;
    }
  | {
      kind: "context_epoch_compacted";
      closed_epoch_id: string;
      end_seq: number;
      strategy: string;
      handoff_cas_ref?: CasRef | null;
      tokens_before: number;
      tokens_after: number;
    }
  | {
      kind: "extension_fact";
      namespace: string;
      ext_type: string;
      critical?: boolean;
      cas_refs?: CasRef[];
      data: Record<string, unknown>;
    }
  | { kind: "unknown"; [key: string]: unknown };

export interface FactEnvelope {
  global_seq: number;
  thread_id: string;
  thread_seq: number;
  fact_id: string;
  fact_type: string;
  schema_version: number;
  causation_id?: string | null;
  correlation_id: string;
  idempotency_key?: string | null;
  created_at_ms: number;
  payload: FactPayload;
}

export type EphemeralDelta =
  | {
      kind: "assistant_text_delta";
      thread_id: string;
      correlation_id: string;
      step_index: number;
      delta: string;
    }
  | ReasoningDelta
  | {
      kind: "tool_output_chunk";
      thread_id: string;
      correlation_id?: string;
      tool_call_id: string;
      stream: string;
      chunk: string;
      offset_bytes?: number;
    }
  | TaskHeartbeat
  | { kind: "meter_updated"; thread_id: string; meter: ResourceMeter }
  | {
      kind: "client_presence";
      thread_id: string;
      client_id: string;
      client_kind: string;
      status: "attached" | "detached";
    }
  | { kind: "unknown"; [key: string]: unknown };

export interface SurfacePayload {
  surface_id: string;
  kind: string;
  schema_version: number;
  revision?: number;
  title?: string | null;
  state_text: string;
  fallback_text: string;
  blocks?: SurfaceBlock[];
  actions?: SurfaceAction[];
  html?: PayloadOrCas | null;
  data?: Record<string, unknown>;
  updated_by?: string | null;
}

export interface ChecklistItem {
  id: string;
  text: string;
  checked: boolean;
}

export interface SelectOption {
  value: string;
  label: string;
}

export type SurfaceBlock =
  | { type: "markdown"; text: string }
  | { type: "kv"; items: [string, string][] }
  | { type: "checklist"; id: string; items: ChecklistItem[] }
  | {
      type: "select";
      id: string;
      label: string;
      options: SelectOption[];
      selected?: string | null;
    }
  | {
      type: "input";
      id: string;
      label: string;
      value: string;
      placeholder?: string | null;
    }
  | { type: "table"; headers: string[]; rows: string[][] };

export interface SurfaceAction {
  id: string;
  label: string;
  style?: string | null;
  prompt?: string | null;
}

export type SurfacePatchInput =
  | { type: "toggle_checklist"; block_id: string; item_id: string; checked: boolean }
  | { type: "set_select"; block_id: string; value: string }
  | { type: "set_input"; block_id: string; value: string }
  | {
      type: "raw";
      data_patch?: Record<string, unknown>;
      state_text?: string | null;
    };

export interface FrameTicketResponse {
  frame_url: string;
}

export interface MermaidRenderResult {
  lines: string[] | null;
  svg?: string | null;
}

export interface HostRequestEnvelope {
  request_id: string;
  request: Record<string, unknown>;
}

export type HostFrame =
  | { frame: "response"; request_id: string; ok: boolean; result?: unknown; error?: string | null }
  | { frame: "fact"; envelope: FactEnvelope }
  | { frame: "delta"; delta: EphemeralDelta };

export function payloadText(payload: PayloadOrCas | undefined): string {
  if (!payload) return "";
  return payload.storage === "inline" ? payload.text : payload.preview;
}

export function localMediaContentType(path: string): string | null {
  const lower = path.trim().toLowerCase();
  const ext = lower.includes(".") ? lower.slice(lower.lastIndexOf(".") + 1) : "";
  switch (ext) {
    case "png":
      return "image/png";
    case "jpg":
    case "jpeg":
      return "image/jpeg";
    case "gif":
      return "image/gif";
    case "webp":
      return "image/webp";
    case "bmp":
      return "image/bmp";
    case "svg":
      return "image/svg+xml";
    case "avif":
      return "image/avif";
    case "pdf":
      return "application/pdf";
    default:
      return null;
  }
}

export function normalizeSurfacePayload(
  data: Partial<SurfacePayload> | null | undefined,
): SurfacePayload | null {
  if (!data || typeof data.surface_id !== "string") return null;
  const stateText = typeof data.state_text === "string" ? data.state_text : "";
  return {
    surface_id: data.surface_id,
    kind: typeof data.kind === "string" ? data.kind : "schema",
    schema_version: typeof data.schema_version === "number" ? data.schema_version : 1,
    revision: typeof data.revision === "number" ? data.revision : 0,
    title: data.title ?? null,
    state_text: stateText,
    fallback_text: typeof data.fallback_text === "string" ? data.fallback_text : stateText,
    blocks: Array.isArray(data.blocks) ? data.blocks : [],
    actions: Array.isArray(data.actions) ? data.actions : [],
    html: data.html ?? null,
    data: data.data ?? {},
    updated_by: data.updated_by ?? null,
  };
}
