// ~keep
// 实例级响应式前端状态仓库：严格消费 FactEnvelope + EphemeralDelta，带 Watermark 去重水位。

import { signal, type Signal } from "nsh";
import {
  payloadText,
  type ContextEpochProjection,
  type DecisionOutcome,
  type EphemeralDelta,
  type FactEnvelope,
  type McpServerStatus,
  type PendingDecisionProjection,
  type ProjectSummary,
  type ResourceMeter,
  type SurfacePayload,
  type ThreadProjection,
  type ThreadStatus,
} from "./protocol";
import { createDefaultTransport, type HostTransport } from "./transport";

export interface TranscriptItem {
  id: string;
  role: "user" | "assistant" | "tool" | "system";
  title?: string;
  text: string;
  isError?: boolean;
}

export interface AppStore {
  readonly transport: HostTransport;
  readonly project: Signal<ProjectSummary>;
  readonly thread: Signal<ThreadProjection>;
  readonly activeEpoch: Signal<ContextEpochProjection | null>;
  readonly pendingDecisions: Signal<PendingDecisionProjection[]>;
  readonly mcpStatuses: Signal<McpServerStatus[]>;
  readonly meter: Signal<ResourceMeter>;
  readonly transcript: Signal<TranscriptItem[]>;
  readonly streamingText: Signal<string>;
  readonly surfaces: Signal<SurfacePayload[]>;
  readonly started: Signal<boolean>;
  readonly compactionLabel: Signal<string>;
  readonly lastGlobalSeq: Signal<number>;
  bootstrap(): Promise<void>;
  submit(text: string): void;
  cancel(): void;
  resolveDecision(token: string, approve: boolean): void;
  applyFact(env: FactEnvelope): void;
  applyDelta(delta: EphemeralDelta): void;
  dispose(): void;
}

export const THREAD_STATUS_LABEL: Record<ThreadStatus, string> = {
  idle: "空闲",
  running: "执行中",
  waiting_decision: "待决策",
  needs_recovery: "待恢复",
  budget_exhausted: "预算熔断",
  archived: "已归档",
};

function basename(path: string): string {
  const clean = path.replace(/\/+$/, "");
  const parts = clean.split("/");
  return parts[parts.length - 1] || clean || "project";
}

export function createAppStore(customTransport?: HostTransport): AppStore {
  const transport = customTransport ?? createDefaultTransport();
  const project = signal<ProjectSummary>({
    name: basename(transport.projectRoot),
    root: transport.projectRoot,
  });
  const thread = signal<ThreadProjection>({
    thread_id: "",
    session_id: null,
    project_root: transport.projectRoot,
    status: "idle",
    head_thread_seq: 0,
    active_epoch_id: null,
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    title: "默认线程",
  });
  const activeEpoch = signal<ContextEpochProjection | null>(null);
  const pendingDecisions = signal<PendingDecisionProjection[]>([]);
  const mcpStatuses = signal<McpServerStatus[]>([]);
  const meter = signal<ResourceMeter>({
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    active_context_tokens_est: 0,
    elapsed_ms: 0,
  });
  const transcript = signal<TranscriptItem[]>([]);
  const streamingText = signal("");
  const surfaces = signal<SurfacePayload[]>([]);
  const started = signal(false);
  const compactionLabel = signal("上下文纪元");
  const lastGlobalSeq = signal(0);

  const seenGlobalSeqs = new Set<number>();
  let unsubscribe: (() => void) | null = null;
  let localCounter = 1;

  const pushItem = (item: Omit<TranscriptItem, "id">) => {
    transcript.update((rows) => [...rows, { ...item, id: `item_${localCounter++}` }]);
  };

  const applyFact = (env: FactEnvelope) => {
    if (seenGlobalSeqs.has(env.global_seq)) {
      return;
    }
    seenGlobalSeqs.add(env.global_seq);
    if (env.global_seq > lastGlobalSeq()) {
      lastGlobalSeq.set(env.global_seq);
    }

    const p = env.payload;
    switch (p.kind) {
      case "user_input_accepted":
        started.set(true);
        pushItem({ role: "user", text: payloadText(p.content) });
        break;
      case "turn_started":
        thread.update((t) => ({ ...t, status: "running" }));
        break;
      case "llm_call_committed": {
        streamingText.set("");
        const text = payloadText(p.assistant_text);
        if (text.length > 0) {
          pushItem({ role: "assistant", text });
        }
        break;
      }
      case "tool_call_planned":
        pushItem({
          role: "tool",
          title: `调用 ${p.wire_name}`,
          text: payloadText(p.arguments),
        });
        break;
      case "tool_call_completed":
        pushItem({
          role: "tool",
          title: `${p.wire_name} ${p.is_error ? "失败" : "完成"}`,
          text: payloadText(p.output),
          isError: p.is_error,
        });
        break;
      case "tool_call_aborted":
        pushItem({
          role: "tool",
          title: `${p.wire_name} 已中止`,
          text: `原因: ${p.reason}`,
          isError: true,
        });
        break;
      case "decision_requested":
        thread.update((t) => ({ ...t, status: "waiting_decision" }));
        pendingDecisions.update((list) => {
          if (list.some((d) => d.decision_token === p.decision_token)) {
            return list;
          }
          return [
            ...list,
            {
              decision_token: p.decision_token,
              thread_id: env.thread_id,
              tool_call_id: p.tool_call_id ?? null,
              request_fact_id: env.fact_id,
              correlation_id: env.correlation_id,
              policy_hash: p.policy_hash,
              request_kind: p.request_kind,
              request_summary: p.summary,
              status: "pending",
              expires_at_ms: p.expires_at_ms,
              created_at_ms: env.created_at_ms,
            },
          ];
        });
        break;
      case "decision_resolved": {
        pendingDecisions.update((list) =>
          list.filter((d) => d.decision_token !== p.decision_token),
        );
        if (pendingDecisions().length === 0) {
          thread.update((t) =>
            t.status === "waiting_decision" ? { ...t, status: "running" } : t,
          );
        }
        const actor = p.actor ? `(${p.actor})` : "";
        pushItem({
          role: "system",
          text: `决策 ${p.decision_token} 已收口：${p.outcome.status}${actor}`,
        });
        break;
      }
      case "turn_completed":
        streamingText.set("");
        thread.update((t) => ({ ...t, status: "idle" }));
        break;
      case "turn_cancelled":
        streamingText.set("");
        thread.update((t) => ({ ...t, status: "idle" }));
        pushItem({ role: "system", text: `轮次已取消：${p.reason}` });
        break;
      case "budget_exhausted":
        streamingText.set("");
        thread.update((t) => ({ ...t, status: "budget_exhausted" }));
        meter.set(p.meter);
        break;
      case "context_epoch_opened":
        activeEpoch.set({
          epoch_id: p.epoch_id,
          thread_id: env.thread_id,
          epoch_index: p.epoch_index,
          model_id: p.model_id,
          start_seq: p.start_seq,
          end_seq: null,
          status: "active",
          rollup: p.rollup,
        });
        break;
      case "context_epoch_compacted":
        compactionLabel.set(`上下文已压缩（${p.strategy}）`);
        activeEpoch.update((ep) => (ep ? { ...ep, end_seq: p.end_seq } : ep));
        break;
      case "extension_fact":
        if (p.namespace === "ui.surface") {
          const data = p.data as unknown as SurfacePayload;
          if (typeof data?.surface_id === "string" && typeof data?.fallback_text === "string") {
            surfaces.update((list) => {
              const filtered = list.filter((s) => s.surface_id !== data.surface_id);
              return [...filtered, data];
            });
          }
        }
        break;
      default:
        break;
    }
  };

  const applyDelta = (delta: EphemeralDelta) => {
    if (delta.kind === "assistant_text_delta" && typeof delta.delta === "string") {
      streamingText.update((s) => s + delta.delta);
    } else if (delta.kind === "meter_updated" && delta.meter) {
      meter.set(delta.meter as ResourceMeter);
    }
  };

  const bootstrap = async () => {
    const attached = await transport.attachThread(transport.projectRoot);
    project.set({
      name: basename(attached.thread.project_root),
      root: attached.thread.project_root,
    });
    thread.set(attached.thread);
    activeEpoch.set(attached.active_epoch ?? null);
    pendingDecisions.set(attached.pending_decisions ?? []);
    meter.update((m) => ({
      ...m,
      total_input_tokens: attached.thread.total_input_tokens,
      total_output_tokens: attached.thread.total_output_tokens,
      total_cached_tokens: attached.thread.total_cached_tokens,
      total_cost_micros: attached.thread.total_cost_micros,
    }));

    try {
      const mcp = await transport.getMcpStatus();
      mcpStatuses.set(mcp);
    } catch {
      mcpStatuses.set([]);
    }

    unsubscribe?.();
    unsubscribe = await transport.subscribe(lastGlobalSeq(), attached.thread.thread_id, {
      onFact: applyFact,
      onDelta: applyDelta,
    });
  };

  const submit = (text: string) => {
    const trimmed = text.trim();
    if (trimmed === "") return;
    // ~keep 同帧退场：首条输入提交即隐藏空态，空态本身永不落入历史流。
    started.set(true);
    const tid = thread().thread_id || "th_local_1";
    const key = `ui:${Date.now()}:${localCounter++}`;
    void transport.submitInput(tid, trimmed, key);
  };

  const cancel = () => {
    const tid = thread().thread_id;
    if (!tid) return;
    void transport.cancelTurn(tid);
  };

  const resolveDecision = (token: string, approve: boolean) => {
    const outcome: DecisionOutcome = approve ? { status: "approved" } : { status: "denied" };
    const actor = transport.mode === "web-ws" ? "web" : "tui";
    const key = `resolve:${token}:${actor}`;
    void transport.resolveDecision(token, outcome, actor, key);
  };

  const dispose = () => {
    unsubscribe?.();
    unsubscribe = null;
  };

  return {
    transport,
    project,
    thread,
    activeEpoch,
    pendingDecisions,
    mcpStatuses,
    meter,
    transcript,
    streamingText,
    surfaces,
    started,
    compactionLabel,
    lastGlobalSeq,
    bootstrap,
    submit,
    cancel,
    resolveDecision,
    applyFact,
    applyDelta,
    dispose,
  };
}

export function formatFooterLine(store: AppStore): string {
  const th = store.thread();
  const status = THREAD_STATUS_LABEL[th.status] ?? th.status;
  const mcps = store.mcpStatuses();
  const ready = mcps.filter((s) => s.phase === "ready").length;
  const m = store.meter();
  const totalTok = m.total_input_tokens + m.total_output_tokens;
  const tokLabel = `tok ${(totalTok / 1000).toFixed(1)}k`;
  const seconds = Math.round(m.elapsed_ms / 1000);
  const minutes = Math.floor(seconds / 60);
  const elapsed = `${minutes}m${String(seconds % 60).padStart(2, "0")}s`;
  return `${status} · MCP ${ready}/${mcps.length} · ${tokLabel} · ${elapsed}`;
}
