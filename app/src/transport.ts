// ~keep
// 同源双传输封装：内嵌 TUI 经 nsh/host 6 动词直通 UDS，浏览器 Web 经同源 /ws 复用同一套 HostFrame，
// 无头 nsh test 注入 MemoryMockTransport 保持确定性。

import { Storage, host } from "nsh";
import {
  normalizeSurfacePayload,
  type AuthExchangeResponse,
  type AttachThreadResponse,
  type DecisionOutcome,
  type EphemeralDelta,
  type FactEnvelope,
  type FrameTicketResponse,
  type HostFrame,
  type McpServerStatus,
  type PresenceEntry,
  type Principal,
  type SessionView,
  type SurfaceBlock,
  type SurfacePatchInput,
  type SurfacePayload,
} from "./protocol";

export interface StreamHandlers {
  onFact: (env: FactEnvelope) => void;
  onDelta: (delta: EphemeralDelta) => void;
  onPresenceSnapshot?: (entries: PresenceEntry[]) => void;
}

export interface HostTransport {
  readonly mode: "nsh-host" | "web-ws" | "mock";
  readonly projectRoot: string;
  attachThread(projectRoot: string, sessionId?: string): Promise<AttachThreadResponse>;
  submitInput(threadId: string, content: string, idempotencyKey: string): Promise<void>;
  cancelTurn(threadId: string): Promise<void>;
  resolveDecision(
    decisionToken: string,
    outcome: DecisionOutcome,
    actor: string,
    idempotencyKey: string,
  ): Promise<void>;
  getSessionView(sessionId: string): Promise<SessionView>;
  getMcpStatus(): Promise<McpServerStatus[]>;
  getPrincipal(): Promise<Principal>;
  patchSurface(
    threadId: string,
    surfaceId: string,
    expectedRevision: number,
    patch: SurfacePatchInput,
  ): Promise<SurfacePayload | null>;
  requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse>;
  subscribe(fromGlobalSeq: number, threadId: string, handlers: StreamHandlers): Promise<() => void>;
}

const DEFAULT_ADMIN_PRINCIPAL: Principal = {
  actor_id: "local",
  role: "admin",
  scope: { kind: "all" },
  invite_id: null,
};

interface BrowserLocationLike {
  hash: string;
  pathname: string;
  search: string;
  protocol: string;
  host: string;
}

interface BrowserHistoryLike {
  replaceState: (data: unknown, title: string, url: string) => void;
}

function browserGlobals(): {
  location?: BrowserLocationLike;
  history?: BrowserHistoryLike;
} {
  return globalThis as unknown as {
    location?: BrowserLocationLike;
    history?: BrowserHistoryLike;
  };
}

function takeInviteTokenFromHash(): string | null {
  const { location, history } = browserGlobals();
  if (!location) return null;
  const hash = location.hash || "";
  if (!hash.startsWith("#invite=")) return null;
  const token = decodeURIComponent(hash.slice("#invite=".length));
  // ~keep 令牌只在 fragment 中短暂存在，读取后立刻清地址栏避免进入日志/Referer。
  history?.replaceState(null, "", location.pathname + location.search);
  return token;
}

export function createDefaultTransport(): HostTransport {
  if (host.available()) {
    return new NshHostTransport();
  }
  const hasBrowserWindow =
    typeof globalThis === "object" &&
    "location" in globalThis &&
    typeof (globalThis as { fetch?: unknown }).fetch === "function" &&
    typeof (globalThis as { WebSocket?: unknown }).WebSocket === "function";
  if (hasBrowserWindow) {
    return new WebSocketTransport();
  }
  return new MemoryMockTransport();
}

class NshHostTransport implements HostTransport {
  readonly mode = "nsh-host" as const;
  readonly projectRoot: string;

  constructor() {
    const raw = host.params.projectRoot;
    this.projectRoot = typeof raw === "string" && raw.length > 0 ? raw : ".";
  }

  async attachThread(projectRoot: string, sessionId?: string): Promise<AttachThreadResponse> {
    return (await host.call("thread.attach", {
      project_root: projectRoot,
      session_id: sessionId ?? null,
    })) as unknown as AttachThreadResponse;
  }

  async submitInput(threadId: string, content: string, idempotencyKey: string): Promise<void> {
    await host.call("thread.submit", {
      thread_id: threadId,
      content,
      source: "tui",
      idempotency_key: idempotencyKey,
    });
  }

  async cancelTurn(threadId: string): Promise<void> {
    await host.call("thread.cancel", { thread_id: threadId });
  }

  async resolveDecision(
    decisionToken: string,
    outcome: DecisionOutcome,
    actor: string,
    idempotencyKey: string,
  ): Promise<void> {
    await host.call("decision.resolve", {
      decision_token: decisionToken,
      outcome,
      actor,
      idempotency_key: idempotencyKey,
    });
  }

  async getSessionView(sessionId: string): Promise<SessionView> {
    return (await host.call("session.get", { session_id: sessionId })) as unknown as SessionView;
  }

  async getMcpStatus(): Promise<McpServerStatus[]> {
    return (await host.call("mcp.status", {})) as unknown as McpServerStatus[];
  }

  async getPrincipal(): Promise<Principal> {
    return DEFAULT_ADMIN_PRINCIPAL;
  }

  async patchSurface(
    threadId: string,
    surfaceId: string,
    expectedRevision: number,
    patch: SurfacePatchInput,
  ): Promise<SurfacePayload | null> {
    const result = await host.call("surface.patch", {
      thread_id: threadId,
      surface_id: surfaceId,
      expected_revision: expectedRevision,
      patch,
    });
    return normalizeSurfacePayload(result as Partial<SurfacePayload>);
  }

  async requestFrameTicket(_threadId: string, _surfaceId: string): Promise<FrameTicketResponse> {
    throw new Error("rich surface overlay is only available in web");
  }

  async subscribe(
    fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    const offFact = host.on("host.fact", (env: unknown) => handlers.onFact(env as FactEnvelope));
    const offDelta = host.on("host.delta", (delta: unknown) =>
      handlers.onDelta(delta as EphemeralDelta),
    );
    await host.call("stream.subscribe", {
      from_global_seq: fromGlobalSeq,
      thread_id: threadId,
      include_ephemeral: true,
    });
    return () => {
      offFact();
      offDelta();
    };
  }
}

class WebSocketTransport implements HostTransport {
  readonly mode = "web-ws" as const;
  readonly projectRoot = ".";
  private ws: WebSocket | null = null;
  private nextReq = 1;
  private principal: Principal = DEFAULT_ADMIN_PRINCIPAL;
  private inviteToken: string | null = null;
  private bearerToken: string | null = null;
  private pending = new Map<string, { resolve: (v: unknown) => void; reject: (e: Error) => void }>();
  private handlers: StreamHandlers | null = null;
  private readyPromise: Promise<void> | null = null;

  private resetConnection(reason: string): void {
    this.ws = null;
    this.readyPromise = null;
    const err = new Error(reason);
    for (const waiter of this.pending.values()) {
      waiter.reject(err);
    }
    this.pending.clear();
  }

  private ensureConnected(): Promise<void> {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      return Promise.resolve();
    }
    if (this.readyPromise) {
      return this.readyPromise;
    }
    this.readyPromise = (async () => {
      try {
        const hashToken = takeInviteTokenFromHash();
        if (hashToken) {
          this.inviteToken = hashToken;
        }
        const inviteToken = this.inviteToken;
        let wsUrl: string;
        let firstFrameToken: string | null = null;
        if (inviteToken) {
          const resp = await fetch("/api/auth/exchange", {
            method: "POST",
            headers: { Authorization: `Bearer ${inviteToken}` },
            cache: "no-store",
          });
          if (!resp.ok) {
            throw new Error(`auth exchange failed: ${resp.status}`);
          }
          const exchange = (await resp.json()) as AuthExchangeResponse;
          this.principal = exchange.principal;
          this.bearerToken = inviteToken;
          const loc = browserGlobals().location;
          const scheme = loc?.protocol === "https:" ? "wss:" : "ws:";
          const host = loc?.host ?? "127.0.0.1";
          wsUrl = `${scheme}//${host}${exchange.ws_path || "/ws"}`;
          firstFrameToken = inviteToken;
        } else {
          const resp = await fetch("/api/bootstrap", { cache: "no-store" });
          if (!resp.ok) {
            throw new Error(`bootstrap failed: ${resp.status}`);
          }
          const boot = (await resp.json()) as {
            ws_url: string;
            token: string;
            principal?: Principal;
          };
          if (boot.principal) this.principal = boot.principal;
          this.bearerToken = boot.token;
          wsUrl = `${boot.ws_url}?token=${encodeURIComponent(boot.token)}`;
        }
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(wsUrl);
          let settled = false;
          let authRequestId: string | null = null;
          const fail = (message: string) => {
            this.resetConnection(message);
            if (!settled) {
              settled = true;
              reject(new Error(message));
            }
          };
          const finishOpen = () => {
            if (settled) return;
            settled = true;
            this.ws = ws;
            resolve();
          };
          ws.onopen = () => {
            if (firstFrameToken) {
              authRequestId = `web_auth_${this.nextReq++}`;
              ws.send(
                JSON.stringify({
                  request_id: authRequestId,
                  request: { method: "authenticate", token: firstFrameToken },
                }),
              );
            } else {
              finishOpen();
            }
          };
          ws.onerror = () => {
            fail("websocket connection failed");
          };
          ws.onclose = () => {
            if (authRequestId) {
              fail("websocket authentication failed");
              return;
            }
            this.resetConnection("websocket closed");
            if (!settled) {
              settled = true;
              reject(new Error("websocket closed before open"));
            }
          };
          ws.onmessage = (ev) => {
            const frame = JSON.parse(String(ev.data)) as HostFrame;
            if (frame.frame === "response") {
              if (authRequestId && frame.request_id === authRequestId) {
                if (!frame.ok) {
                  ws.close();
                  fail(frame.error ?? "websocket authentication failed");
                  return;
                }
                authRequestId = null;
                finishOpen();
                return;
              }
              const waiter = this.pending.get(frame.request_id);
              if (!waiter) return;
              this.pending.delete(frame.request_id);
              if (frame.ok) {
                waiter.resolve(frame.result);
              } else {
                waiter.reject(new Error(frame.error ?? "host rpc failed"));
              }
            } else if (frame.frame === "fact") {
              this.handlers?.onFact(frame.envelope);
            } else if (frame.frame === "delta") {
              this.handlers?.onDelta(frame.delta);
            }
          };
        });
      } catch (err) {
        this.resetConnection(err instanceof Error ? err.message : "websocket bootstrap failed");
        throw err;
      }
    })();
    return this.readyPromise;
  }

  private async rpc<T>(request: Record<string, unknown>): Promise<T> {
    await this.ensureConnected();
    const request_id = `web_${this.nextReq++}`;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(request_id, {
        resolve: (v) => resolve(v as T),
        reject,
      });
      this.ws?.send(JSON.stringify({ request_id, request }));
    });
  }

  attachThread(projectRoot: string, sessionId?: string): Promise<AttachThreadResponse> {
    return this.rpc<AttachThreadResponse>({
      method: "open_or_attach_thread",
      project_root: projectRoot,
      session_id: sessionId ?? null,
    });
  }

  async submitInput(threadId: string, content: string, idempotencyKey: string): Promise<void> {
    await this.rpc({
      method: "submit_input",
      thread_id: threadId,
      content,
      attachments: [],
      source: "web",
      idempotency_key: idempotencyKey,
    });
  }

  async cancelTurn(threadId: string): Promise<void> {
    await this.rpc({ method: "cancel_turn", thread_id: threadId });
  }

  async resolveDecision(
    decisionToken: string,
    outcome: DecisionOutcome,
    actor: string,
    idempotencyKey: string,
  ): Promise<void> {
    await this.rpc({
      method: "resolve_decision",
      decision_token: decisionToken,
      outcome,
      actor,
      idempotency_key: idempotencyKey,
    });
  }

  getSessionView(sessionId: string): Promise<SessionView> {
    return this.rpc<SessionView>({ method: "get_session_view", session_id: sessionId });
  }

  getMcpStatus(): Promise<McpServerStatus[]> {
    return this.rpc<McpServerStatus[]>({ method: "get_mcp_status" });
  }

  async getPrincipal(): Promise<Principal> {
    await this.ensureConnected();
    return this.principal;
  }

  patchSurface(
    threadId: string,
    surfaceId: string,
    expectedRevision: number,
    patch: SurfacePatchInput,
  ): Promise<SurfacePayload | null> {
    return this.rpc<SurfacePayload | null>({
      method: "surface_patch",
      thread_id: threadId,
      surface_id: surfaceId,
      expected_revision: expectedRevision,
      patch,
    }).then((value) => normalizeSurfacePayload(value as Partial<SurfacePayload>));
  }

  async requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse> {
    await this.ensureConnected();
    if (!this.bearerToken) throw new Error("missing bearer token");
    const resp = await fetch(
      `/api/surfaces/${encodeURIComponent(threadId)}/${encodeURIComponent(surfaceId)}/frame-ticket`,
      {
        method: "POST",
        headers: { Authorization: `Bearer ${this.bearerToken}` },
        cache: "no-store",
      },
    );
    if (!resp.ok) throw new Error(`frame ticket failed: ${resp.status}`);
    return (await resp.json()) as FrameTicketResponse;
  }

  async subscribe(
    fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    this.handlers = handlers;
    const result = await this.rpc<{ subscribed: boolean; active_presences?: PresenceEntry[] }>({
      method: "subscribe_facts",
      from_global_seq: fromGlobalSeq,
      thread_id: threadId,
      include_ephemeral: true,
    });
    if (result?.active_presences) {
      handlers.onPresenceSnapshot?.(result.active_presences);
    }
    return () => {
      this.handlers = null;
    };
  }
}

// ~keep 无头 nsh test 与离线预览用内存传输，支持测试直接注入外部 FactEnvelope 验证多端同步与去重。
export class MemoryMockTransport implements HostTransport {
  readonly mode = "mock" as const;
  readonly projectRoot = "~/Projects/xylitol";
  private handlers: StreamHandlers | null = null;
  private seq = 10;
  private principal: Principal;
  private surfaces = new Map<string, SurfacePayload>();
  private surfacesLoaded = false;

  constructor(principal?: Principal) {
    this.principal = principal ?? DEFAULT_ADMIN_PRINCIPAL;
  }

  async attachThread(projectRoot: string): Promise<AttachThreadResponse> {
    await this.ensureSurfacesLoaded();
    return {
      thread: {
        thread_id: "th_local_1",
        session_id: "sess_local_1",
        project_root: projectRoot,
        status: "idle",
        head_thread_seq: 10,
        active_epoch_id: "ep_1",
        total_input_tokens: 12_400,
        total_output_tokens: 3_200,
        total_cached_tokens: 8_000,
        total_cost_micros: 0,
        title: "nsh 跨端主干",
      },
      active_epoch: {
        epoch_id: "ep_1",
        thread_id: "th_local_1",
        epoch_index: 1,
        model_id: "neutral",
        start_seq: 1,
        end_seq: 10,
        status: "active",
        rollup: {
          goal: "跑通 nsh TUI 与 Web 同源最小链路",
          progress: [],
          decisions: [
            {
              id: "dec_1",
              title: "决策门升级为一等组件",
              rationale: "DecisionGate 直接消费 Fact 账本，SurfacePayload 仅作可选扩展槽",
            },
          ],
          verifications: [
            {
              id: "ver_1",
              command_or_source: "just qa",
              summary: "cargo build -p xylitol-cli 通过",
              status: { state: "valid" },
            },
          ],
          open_questions: [],
        },
      },
      pending_decisions: [
        {
          decision_token: "dec_tok_1",
          thread_id: "th_local_1",
          tool_call_id: "tc_write_1",
          request_fact_id: "fact_req_1",
          correlation_id: "corr_1",
          policy_hash: "policy_v1",
          request_kind: "tool_execution",
          request_summary: { tool: "fs.write", detail: "app/src/components/Footer.tsx" },
          status: "pending",
          expires_at_ms: 9_999_999_999_999,
          created_at_ms: 1_700_000_000_000,
        },
      ],
    };
  }

  async submitInput(threadId: string, content: string): Promise<void> {
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: threadId,
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: "user.input_accepted",
      schema_version: 1,
      correlation_id: "corr_mock",
      created_at_ms: Date.now(),
      payload: {
        kind: "user_input_accepted",
        content: { storage: "inline", text: content },
        source: "mock",
      },
    });
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: threadId,
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: "tool.call_completed",
      schema_version: 1,
      correlation_id: "corr_mock",
      created_at_ms: Date.now(),
      payload: {
        kind: "tool_call_completed",
        tool_call_id: "tc_check",
        wire_name: "shell",
        is_error: false,
        output: { storage: "inline", text: "ok: 0 warnings" },
        exit_code: 0,
      },
    });
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: threadId,
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: "llm.call_committed",
      schema_version: 1,
      correlation_id: "corr_mock",
      created_at_ms: Date.now(),
      payload: {
        kind: "llm_call_committed",
        assistant_text: { storage: "inline", text: `已收到：${content}` },
        model_id: "neutral",
      },
    });
  }

  async cancelTurn(): Promise<void> {}

  async resolveDecision(
    decisionToken: string,
    outcome: DecisionOutcome,
    actor: string,
  ): Promise<void> {
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: "th_local_1",
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: "decision.resolved",
      schema_version: 1,
      correlation_id: "corr_1",
      created_at_ms: Date.now(),
      payload: {
        kind: "decision_resolved",
        decision_token: decisionToken,
        tool_call_id: "tc_write_1",
        outcome,
        actor,
        reason: null,
      },
    });
  }

  async getSessionView(sessionId: string): Promise<SessionView> {
    return {
      session_id: sessionId,
      primary_thread_id: "th_local_1",
      thread_ids: ["th_local_1"],
      project_root: this.projectRoot,
      title: "nsh 跨端主干",
    };
  }

  async getMcpStatus(): Promise<McpServerStatus[]> {
    return [
      { server_id: "docs", phase: "ready", tool_count: 2, generation: 1 },
      { server_id: "git", phase: "ready", tool_count: 3, generation: 1 },
      { server_id: "remote", phase: "connecting", tool_count: 0, generation: 1 },
    ];
  }

  async getPrincipal(): Promise<Principal> {
    return this.principal;
  }

  async patchSurface(
    _threadId: string,
    surfaceId: string,
    expectedRevision: number,
    patch: SurfacePatchInput,
  ): Promise<SurfacePayload | null> {
    await this.ensureSurfacesLoaded();
    const current = this.surfaces.get(surfaceId);
    if (!current) throw new Error(`surface ${surfaceId} not found`);
    if ((current.revision ?? 0) !== expectedRevision) {
      throw new Error(`surface ${surfaceId} revision conflict`);
    }
    const next = applySurfacePatchLocally(current, patch, this.principal.actor_id);
    this.surfaces.set(surfaceId, next);
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: _threadId,
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: "extension.fact",
      schema_version: 1,
      correlation_id: "corr_mock",
      created_at_ms: Date.now(),
      payload: {
        kind: "extension_fact",
        namespace: "ui.surface",
        ext_type: "patch",
        data: next as unknown as Record<string, unknown>,
      },
    });
    return next;
  }

  async requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse> {
    return {
      frame_url: `mock://surface/${encodeURIComponent(threadId)}/${encodeURIComponent(surfaceId)}`,
    };
  }

  async subscribe(
    _fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    this.handlers = handlers;
    handlers.onPresenceSnapshot?.([
      {
        client_id: `${this.principal.actor_id}@mock`,
        client_kind: `mock:${this.principal.role}`,
        actor_id: this.principal.actor_id,
        role: this.principal.role,
        thread_id: threadId,
      },
    ]);
    return () => {
      this.handlers = null;
    };
  }

  emitFact(env: FactEnvelope): void {
    this.handlers?.onFact(env);
  }

  emitDelta(delta: EphemeralDelta): void {
    this.handlers?.onDelta(delta);
  }

  private async ensureSurfacesLoaded(): Promise<void> {
    if (this.surfacesLoaded) return;
    this.surfacesLoaded = true;
    try {
      const raw = await Storage.getItem("xylitol.preview.surfaces");
      if (!raw) return;
      const parsed = JSON.parse(raw) as unknown;
      if (!Array.isArray(parsed)) return;
      for (const item of parsed) {
        const payload = normalizeSurfacePayload(item as Partial<SurfacePayload>);
        if (payload) this.surfaces.set(payload.surface_id, payload);
      }
    } catch {
      // ~keep 预览存储损坏时保持空表面集合，真实服务端仍是唯一真源。
    }
  }
}

function renderBlocksStateText(title: string | null | undefined, blocks: SurfaceBlock[]): string {
  const lines: string[] = [];
  if (title && title.trim()) lines.push(title.trim());
  for (const block of blocks) {
    switch (block.type) {
      case "markdown":
        lines.push(block.text.trimEnd());
        break;
      case "kv":
        for (const [key, value] of block.items) lines.push(`${key}: ${value}`);
        break;
      case "checklist":
        for (const item of block.items) lines.push(`- [${item.checked ? "x" : " "}] ${item.text}`);
        break;
      case "select":
        lines.push(`${block.label}: ${block.selected ?? ""}`);
        break;
      case "input":
        lines.push(`${block.label}: ${block.value}`);
        break;
      case "table":
        if (block.headers.length > 0) lines.push(block.headers.join(" | "));
        for (const row of block.rows) lines.push(row.join(" | "));
        break;
    }
  }
  return lines.join("\n").slice(0, 4096);
}

function applySurfacePatchLocally(
  surface: SurfacePayload,
  patch: SurfacePatchInput,
  actor: string,
): SurfacePayload {
  const blocks: SurfaceBlock[] = (surface.blocks ?? []).map((block) => {
    if (block.type === "checklist") {
      return { ...block, items: block.items.map((item) => ({ ...item })) };
    }
    if (block.type === "select") {
      return { ...block, options: block.options.map((option) => ({ ...option })) };
    }
    return { ...block };
  });
  let stateText = surface.state_text;
  let data = surface.data ?? {};
  let track1 = false;
  if (patch.type === "toggle_checklist") {
    for (const block of blocks) {
      if (block.type === "checklist" && block.id === patch.block_id) {
        for (const item of block.items) {
          if (item.id === patch.item_id) item.checked = patch.checked;
        }
        track1 = true;
      }
    }
  } else if (patch.type === "set_select") {
    for (const block of blocks) {
      if (block.type === "select" && block.id === patch.block_id) {
        block.selected = patch.value;
        track1 = true;
      }
    }
  } else if (patch.type === "set_input") {
    for (const block of blocks) {
      if (block.type === "input" && block.id === patch.block_id) {
        block.value = patch.value;
        track1 = true;
      }
    }
  } else if (patch.type === "raw") {
    if (patch.data_patch) data = { ...data, ...patch.data_patch };
    if (patch.state_text && patch.state_text.trim()) stateText = patch.state_text;
  }
  if (track1) stateText = renderBlocksStateText(surface.title, blocks);
  return {
    ...surface,
    blocks,
    data,
    state_text: stateText,
    fallback_text: surface.fallback_text || stateText,
    revision: (surface.revision ?? 0) + 1,
    updated_by: actor,
  };
}
