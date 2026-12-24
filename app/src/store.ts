// ~keep
// 实例级响应式前端状态仓库：严格消费 FactEnvelope + EphemeralDelta，带 Watermark 去重水位。

import { Storage, signal, type Signal } from "nsh";
import {
  normalizeSurfacePayload,
  payloadText,
  type ContextEpochProjection,
  type DecisionOutcome,
  type EphemeralDelta,
  type FactEnvelope,
  type McpServerStatus,
  type PendingDecisionProjection,
  type PresenceEntry,
  type Principal,
  type PrincipalRole,
  type ProjectSummary,
  type ResourceMeter,
  type SurfaceAction,
  type SurfacePatchInput,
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
  readonly principal: Signal<Principal>;
  readonly presences: Signal<PresenceEntry[]>;
  readonly meter: Signal<ResourceMeter>;
  readonly transcript: Signal<TranscriptItem[]>;
  readonly streamingText: Signal<string>;
  readonly surfaces: Signal<SurfacePayload[]>;
  readonly started: Signal<boolean>;
  readonly compactionLabel: Signal<string>;
  readonly lastGlobalSeq: Signal<number>;
  bootstrap(): Promise<void>;
  isReadOnly(): boolean;
  submit(text: string): void;
  cancel(): void;
  resolveDecision(token: string, approve: boolean): void;
  patchSurface(
    surfaceId: string,
    patch: SurfacePatchInput,
    expectedRevision?: number,
  ): Promise<SurfacePayload | null>;
  triggerSurfaceAction(
    surface: SurfacePayload,
    action: SurfaceAction,
    pendingPatch?: SurfacePatchInput,
  ): void;
  openRichView(surface: SurfacePayload): Promise<void>;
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

function parsePresenceRole(clientKind: string): PrincipalRole | undefined {
  const role = clientKind.split(":")[1];
  if (role === "viewer" || role === "participant" || role === "editor" || role === "admin") {
    return role;
  }
  return undefined;
}

const PREVIEW_PRINCIPAL_STORAGE_KEY = "xylitol.preview.principal";

async function readPreviewPrincipal(): Promise<Principal | null> {
  try {
    const raw = await Storage.getItem(PREVIEW_PRINCIPAL_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<Principal>;
    if (typeof parsed.actor_id !== "string") return null;
    if (
      parsed.role !== "viewer" &&
      parsed.role !== "participant" &&
      parsed.role !== "editor" &&
      parsed.role !== "admin"
    ) {
      return null;
    }
    return {
      actor_id: parsed.actor_id,
      role: parsed.role,
      scope: parsed.scope,
      invite_id: parsed.invite_id ?? null,
    };
  } catch {
    return null;
  }
}

const PREVIEW_SURFACES_STORAGE_KEY = "xylitol.preview.surfaces";

async function readPreviewSurfaces(): Promise<SurfacePayload[] | null> {
  try {
    const raw = await Storage.getItem(PREVIEW_SURFACES_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return null;
    const rows: SurfacePayload[] = [];
    for (const item of parsed) {
      const payload = normalizeSurfacePayload(item as Partial<SurfacePayload>);
      if (payload) rows.push(payload);
    }
    return rows;
  } catch {
    return null;
  }
}

function upsertSurface(list: SurfacePayload[], next: SurfacePayload): SurfacePayload[] {
  const filtered = list.filter((surface) => surface.surface_id !== next.surface_id);
  return [...filtered, next];
}

interface RichOverlayOpenOptions {
  surfaceId: string;
  frameUrl: string;
  title?: string;
  role: PrincipalRole;
  state: SurfacePayload;
  onPatch?: (patch: SurfacePatchInput) => void;
  onAction?: (actionId: string, prompt?: string) => void;
  onClose?: () => void;
}

interface RichOverlayApi {
  open(options: RichOverlayOpenOptions): void;
  update(options: { surfaceId: string; state: SurfacePayload }): void;
  close(surfaceId: string): void;
}

function richOverlayApi(): RichOverlayApi | null {
  const parent = (globalThis as { parent?: { __xylitolOverlay?: RichOverlayApi } }).parent;
  return parent?.__xylitolOverlay ?? null;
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
  const principal = signal<Principal>({
    actor_id: "local",
    role: "admin",
    scope: { kind: "all" },
    invite_id: null,
  });
  const presences = signal<PresenceEntry[]>([]);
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
  const richOpen = new Set<string>();

  const pushItem = (item: Omit<TranscriptItem, "id">) => {
    transcript.update((rows) => [...rows, { ...item, id: `item_${localCounter++}` }]);
  };

  const syncRichOverlay = () => {
    const api = richOverlayApi();
    if (!api) return;
    for (const surfaceId of Array.from(richOpen)) {
      const current = surfaces().find((surface) => surface.surface_id === surfaceId);
      if (!current) {
        richOpen.delete(surfaceId);
        api.close(surfaceId);
      } else {
        api.update({ surfaceId, state: current });
      }
    }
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
          const extType = typeof p.ext_type === "string" ? p.ext_type : "";
          const data = normalizeSurfacePayload(p.data as Partial<SurfacePayload>);
          if (extType === "close") {
            const surfaceId =
              data?.surface_id ??
              (typeof p.data?.surface_id === "string" ? p.data.surface_id : null);
            if (surfaceId) {
              surfaces.update((list) =>
                list.filter((surface) => surface.surface_id !== surfaceId),
              );
            }
          } else if (
            data &&
            (extType === "surface.present" || extType === "upsert" || extType === "patch")
          ) {
            surfaces.update((list) => upsertSurface(list, data));
          }
          syncRichOverlay();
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
    } else if (delta.kind === "client_presence") {
      if (delta.status === "attached") {
        const actorId = delta.client_id.includes("@")
          ? delta.client_id.split("@")[0]
          : delta.client_id;
        presences.update((list) => {
          const filtered = list.filter((entry) => entry.client_id !== delta.client_id);
          return [
            ...filtered,
            {
              client_id: delta.client_id,
              client_kind: delta.client_kind,
              actor_id: actorId,
              role: parsePresenceRole(delta.client_kind),
              thread_id: delta.thread_id,
            },
          ];
        });
      } else {
        presences.update((list) => list.filter((entry) => entry.client_id !== delta.client_id));
      }
    }
  };

  const isReadOnly = () => principal().role === "viewer";

  const bootstrap = async () => {
    let sessionPrincipal = await transport.getPrincipal();
    // ~keep 无头离线预览可用 Storage 注入只读主体；真实连接模式永远以服务端鉴权结果为准。
    if (transport.mode === "mock") {
      const preview = await readPreviewPrincipal();
      if (preview) sessionPrincipal = preview;
    }
    principal.set(sessionPrincipal);
    if (transport.mode === "mock") {
      const previewSurfaces = await readPreviewSurfaces();
      if (previewSurfaces) surfaces.set(previewSurfaces);
    }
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
      onPresenceSnapshot: (entries) => {
        presences.set(
          entries.map((entry) => ({
            ...entry,
            thread_id: entry.thread_id ?? attached.thread.thread_id,
          })),
        );
      },
    });
  };

  const submit = (text: string) => {
    const trimmed = text.trim();
    if (trimmed === "") return;
    if (isReadOnly()) return;
    // ~keep 同帧退场：首条输入提交即隐藏空态，空态本身永不落入历史流。
    started.set(true);
    const tid = thread().thread_id || "th_local_1";
    const key = `ui:${Date.now()}:${localCounter++}`;
    void transport.submitInput(tid, trimmed, key);
  };

  const cancel = () => {
    if (isReadOnly()) return;
    const tid = thread().thread_id;
    if (!tid) return;
    void transport.cancelTurn(tid);
  };

  const resolveDecision = (token: string, approve: boolean) => {
    if (isReadOnly()) return;
    const outcome: DecisionOutcome = approve ? { status: "approved" } : { status: "denied" };
    const actor = transport.mode === "web-ws" ? "web" : "tui";
    const key = `resolve:${token}:${actor}`;
    void transport.resolveDecision(token, outcome, actor, key);
  };

  const patchSurface = async (
    surfaceId: string,
    patch: SurfacePatchInput,
    expectedRevision?: number,
  ): Promise<SurfacePayload | null> => {
    if (isReadOnly()) return null;
    const current = surfaces().find((surface) => surface.surface_id === surfaceId);
    if (!current) return null;
    const tid = thread().thread_id;
    if (!tid) return null;
    const revision = expectedRevision ?? current.revision ?? 0;
    try {
      const updated = await transport.patchSurface(tid, surfaceId, revision, patch);
      if (updated) {
        surfaces.update((list) => upsertSurface(list, updated));
        syncRichOverlay();
      }
      return updated;
    } catch (err) {
      pushItem({
        role: "system",
        text: `Surface 更新失败：${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const triggerSurfaceAction = (
    surface: SurfacePayload,
    action: SurfaceAction,
    pendingPatch?: SurfacePatchInput,
  ) => {
    if (isReadOnly()) return;
    const run = async () => {
      let revision = surface.revision ?? 0;
      if (pendingPatch) {
        const updated = await patchSurface(surface.surface_id, pendingPatch, revision);
        if (updated) revision = updated.revision ?? revision + 1;
      } else {
        const current = surfaces().find((item) => item.surface_id === surface.surface_id);
        if (current) revision = current.revision ?? revision;
      }
      const prompt = (action.prompt ?? action.label ?? "").trim();
      const content = `[surface:${surface.surface_id}@rev${revision}] ${prompt}`.trimEnd();
      started.set(true);
      const tid = thread().thread_id || "th_local_1";
      const key = `surface:${surface.surface_id}:${action.id}:${Date.now()}:${localCounter++}`;
      await transport.submitInput(tid, content, key);
    };
    void run();
  };

  const openRichView = async (surface: SurfacePayload) => {
    const api = richOverlayApi();
    if (!api) return;
    const tid = thread().thread_id;
    if (!tid) return;
    try {
      const ticket = await transport.requestFrameTicket(tid, surface.surface_id);
      richOpen.add(surface.surface_id);
      api.open({
        surfaceId: surface.surface_id,
        frameUrl: ticket.frame_url,
        title: surface.title ?? surface.kind,
        role: principal().role,
        state: surface,
        onPatch: (patch) => {
          const current = surfaces().find((item) => item.surface_id === surface.surface_id);
          if (current) void patchSurface(current.surface_id, patch, current.revision ?? 0);
        },
        onAction: (actionId, prompt) => {
          const current = surfaces().find((item) => item.surface_id === surface.surface_id);
          if (!current) return;
          const existing = (current.actions ?? []).find((action) => action.id === actionId);
          const action: SurfaceAction =
            existing ??
            {
              id: actionId,
              label: prompt && prompt.trim() ? prompt : actionId,
              prompt: prompt && prompt.trim() ? prompt : actionId,
            };
          triggerSurfaceAction(current, action);
        },
        onClose: () => {
          richOpen.delete(surface.surface_id);
        },
      });
    } catch (err) {
      pushItem({
        role: "system",
        text: `打开富视图失败：${err instanceof Error ? err.message : String(err)}`,
        isError: true,
      });
    }
  };

  const dispose = () => {
    unsubscribe?.();
    unsubscribe = null;
    const api = richOverlayApi();
    if (api) {
      for (const surfaceId of Array.from(richOpen)) {
        api.close(surfaceId);
      }
    }
    richOpen.clear();
  };

  return {
    transport,
    project,
    thread,
    activeEpoch,
    pendingDecisions,
    mcpStatuses,
    principal,
    presences,
    meter,
    transcript,
    streamingText,
    surfaces,
    started,
    compactionLabel,
    lastGlobalSeq,
    bootstrap,
    isReadOnly,
    submit,
    cancel,
    resolveDecision,
    patchSurface,
    triggerSurfaceAction,
    openRichView,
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
