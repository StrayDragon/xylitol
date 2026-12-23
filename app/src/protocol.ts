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

export type DecisionOutcome =
  | { status: "approved"; grant?: unknown }
  | { status: "denied" }
  | { status: "expired" }
  | { status: "invalidated"; reason: unknown }
  | { status: "recovery_resolved"; resolution: unknown };

export type FactPayload =
  | { kind: "user_input_accepted"; content: PayloadOrCas; source: string }
  | { kind: "llm_call_committed"; assistant_text: PayloadOrCas; model_id: string }
  | { kind: "tool_call_planned"; tool_call_id: string; wire_name: string; arguments: PayloadOrCas }
  | {
      kind: "tool_call_completed";
      tool_call_id: string;
      wire_name: string;
      is_error: boolean;
      output: PayloadOrCas;
      exit_code?: number | null;
    }
  | { kind: "tool_call_aborted"; tool_call_id: string; wire_name: string; reason: string }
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
  | { kind: "turn_started" }
  | { kind: "turn_completed"; total_steps: number }
  | { kind: "turn_cancelled"; reason: string }
  | { kind: "budget_exhausted"; meter: ResourceMeter }
  | {
      kind: "context_epoch_opened";
      epoch_id: string;
      epoch_index: number;
      model_id: string;
      start_seq: number;
      rollup: EpochRollup;
    }
  | {
      kind: "context_epoch_compacted";
      closed_epoch_id: string;
      end_seq: number;
      strategy: string;
      tokens_before: number;
      tokens_after: number;
    }
  | {
      kind: "extension_fact";
      namespace: string;
      ext_type: string;
      critical?: boolean;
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
  correlation_id: string;
  created_at_ms: number;
  payload: FactPayload;
}

export type EphemeralDelta =
  | { kind: "assistant_text_delta"; thread_id: string; correlation_id: string; step_index: number; delta: string }
  | { kind: "tool_output_chunk"; thread_id: string; tool_call_id: string; stream: string; chunk: string }
  | { kind: "meter_updated"; thread_id: string; meter: ResourceMeter }
  | { kind: "unknown"; [key: string]: unknown };

export interface SurfacePayload {
  surface_id: string;
  kind: string;
  schema_version: number;
  title?: string | null;
  state_text: string;
  fallback_text: string;
  data?: Record<string, unknown>;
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
