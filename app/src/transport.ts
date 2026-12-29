// ~keep
// 同源双传输封装：内嵌 TUI 经 nsh/host 受控动词直通 UDS，浏览器 Web 经同源 /ws 复用同一套 HostFrame，
// 无头 nsh test 注入 MemoryMockTransport 保持确定性。

import { Storage, host } from "nsh";
import { renderMermaidAscii } from "./mermaid";
import type { CompactionAudit } from "./compaction";
import {
  normalizeSurfacePayload,
  type AttachThreadResponse,
  type AuthExchangeResponse,
  type CasRef,
  type CompactEpochResponse,
  type CreateThreadRequest,
  type DecisionOutcome,
  type EphemeralDelta,
  type FactEnvelope,
  type FrameTicketResponse,
  type HostFrame,
  type ListModelsResponse,
  type ListProjectFilesRequest,
  type McpServerStatus,
  type MermaidRenderResult,
  type ModelCatalogView,
  type PresenceEntry,
  type Principal,
  type ProjectFileEntry,
  type PutCasBlobRequest,
  type PutCasBlobResponse,
  type ReadCasBlobResponse,
  type SessionView,
  type SkillSummary,
  type SurfaceBlock,
  type SurfacePatchInput,
  type SurfacePayload,
  type SwitchModelRequest,
  type SwitchModelResponse,
  type ThreadProjection,
  type ThreadSummary,
} from "./protocol";

export interface StreamHandlers {
  onFact: (env: FactEnvelope) => void;
  onDelta: (delta: EphemeralDelta) => void;
  onPresenceSnapshot?: (entries: PresenceEntry[]) => void;
  onConnectionState?: (state: "connected" | "reconnecting" | "disconnected") => void;
}

export interface HostTransport {
  readonly mode: "nsh-host" | "web-ws" | "mock";
  readonly projectRoot: string;
  attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse>;
  listThreads(projectRoot?: string): Promise<ThreadSummary[]>;
  createThread(req: CreateThreadRequest): Promise<AttachThreadResponse>;
  submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void>;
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
  listModels(threadId?: string): Promise<ListModelsResponse>;
  switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse>;
  compactEpoch(threadId: string, instructions?: string): Promise<CompactEpochResponse>;
  listProjectFiles(req: ListProjectFilesRequest): Promise<ProjectFileEntry[]>;
  listSkills(projectRoot?: string): Promise<SkillSummary[]>;
  readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
    tailBytes?: number,
  ): Promise<ReadCasBlobResponse>;
  putCasBlob(req: PutCasBlobRequest): Promise<PutCasBlobResponse>;
  requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse>;
  renderMermaid(source: string, width: number): Promise<MermaidRenderResult | null>;
  subscribe(fromGlobalSeq: number, threadId: string, handlers: StreamHandlers): Promise<() => void>;
  close?(): void;
}

export const MAX_CAS_BLOB_BYTES = 16 * 1024 * 1024;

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

function base64DecodedLength(value: string): number {
  const trimmed = value.trim();
  if (trimmed.length === 0) return 0;
  let padding = 0;
  if (trimmed.endsWith("==")) padding = 2;
  else if (trimmed.endsWith("=")) padding = 1;
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding);
}

function assertCasBlobSize(dataBase64: string): void {
  if (base64DecodedLength(dataBase64) > MAX_CAS_BLOB_BYTES) {
    throw new Error(`cas blob exceeds ${MAX_CAS_BLOB_BYTES} bytes`);
  }
}

function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        index += 1;
      } else {
        bytes += 3;
      }
    } else bytes += 3;
  }
  return bytes;
}

function utf8Slice(value: string, offset: number, maxBytes: number): { text: string; start: number } {
  const total = utf8ByteLength(value);
  const start = Math.max(0, Math.min(offset, total));
  let seen = 0;
  let byteStart = 0;
  for (let index = 0; index < value.length; ) {
    const code = value.charCodeAt(index);
    let width = 1;
    let bytes = 1;
    if (code < 0x80) {
      bytes = 1;
      width = 1;
    } else if (code < 0x800) {
      bytes = 2;
      width = 1;
    } else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes = 4;
        width = 2;
      } else {
        bytes = 3;
        width = 1;
      }
    } else {
      bytes = 3;
      width = 1;
    }
    if (seen + bytes > start) break;
    seen += bytes;
    byteStart += width;
    index += width;
  }
  let end = byteStart;
  let consumed = 0;
  for (let index = byteStart; index < value.length && consumed < maxBytes; ) {
    const code = value.charCodeAt(index);
    let bytes = 1;
    let width = 1;
    if (code < 0x80) {
      bytes = 1;
      width = 1;
    } else if (code < 0x800) {
      bytes = 2;
      width = 1;
    } else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes = 4;
        width = 2;
      } else {
        bytes = 3;
        width = 1;
      }
    } else {
      bytes = 3;
      width = 1;
    }
    if (consumed + bytes > maxBytes) break;
    consumed += bytes;
    end += width;
    index += width;
  }
  return { text: value.slice(byteStart, end), start };
}

function decodeBase64(value: string): string {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const clean = value.replace(/[^A-Za-z0-9+/=]/g, "");
  let output = "";
  let buffer = 0;
  let bits = 0;
  for (const char of clean) {
    if (char === "=") break;
    const index = alphabet.indexOf(char);
    if (index < 0) continue;
    buffer = (buffer << 6) | index;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      output += String.fromCharCode((buffer >> bits) & 0xff);
    }
  }
  return output;
}

function fakeBlake3(seed: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  let out = "";
  for (let round = 0; round < 64; round += 1) {
    for (let index = 0; index < seed.length; index += 1) {
      const code = seed.charCodeAt(index);
      h1 = Math.imul(h1 ^ code, 0x01000193) >>> 0;
      h2 = Math.imul(h2 + code + round, 0x85ebca6b) >>> 0;
    }
    out += (h1 >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, 64);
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

  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    return (await host.call("thread.attach", {
      project_root: projectRoot,
      session_id: sessionId ?? null,
      thread_id: threadId ?? null,
    })) as unknown as AttachThreadResponse;
  }

  async listThreads(projectRoot?: string): Promise<ThreadSummary[]> {
    const result = (await host.call("thread.list", {
      project_root: projectRoot ?? this.projectRoot,
    })) as unknown as { threads?: ThreadSummary[] };
    return Array.isArray(result?.threads) ? result.threads : [];
  }

  async createThread(req: CreateThreadRequest): Promise<AttachThreadResponse> {
    return (await host.call("thread.create", {
      project_root: req.project_root,
      worktree_path: req.worktree_path ?? null,
      session_id: req.session_id ?? null,
      parent_thread_id: req.parent_thread_id ?? null,
      fork_at_seq: req.fork_at_seq ?? null,
      title: req.title ?? null,
      initial_goal: req.initial_goal ?? null,
      model_id: req.model_id ?? null,
      profile_name: req.profile_name ?? null,
    })) as unknown as AttachThreadResponse;
  }

  async submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void> {
    await host.call("thread.submit", {
      thread_id: threadId,
      content,
      attachments: attachments ?? [],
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

  async listModels(threadId?: string): Promise<ListModelsResponse> {
    return (await host.call("model.list", {
      thread_id: threadId ?? null,
    })) as unknown as ListModelsResponse;
  }

  async switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse> {
    const payload: Record<string, unknown> = {
      thread_id: req.thread_id,
      model_id: req.model_id,
      profile_name: req.profile_name ?? null,
      mode: req.mode ?? null,
      dry_run: req.dry_run ?? false,
    };
    if (req.reasoning_effort !== undefined) {
      payload.reasoning_effort = req.reasoning_effort;
    }
    return (await host.call("model.switch", payload)) as unknown as SwitchModelResponse;
  }

  async compactEpoch(threadId: string, instructions?: string): Promise<CompactEpochResponse> {
    return (await host.call("epoch.compact", {
      thread_id: threadId,
      instructions: instructions ?? null,
    })) as unknown as CompactEpochResponse;
  }

  async listProjectFiles(req: ListProjectFilesRequest): Promise<ProjectFileEntry[]> {
    const result = (await host.call("project.files", {
      thread_id: req.thread_id ?? null,
      project_root: req.project_root ?? this.projectRoot,
      query: req.query ?? null,
      limit: req.limit ?? null,
    })) as unknown as { files?: unknown[] };
    const files = Array.isArray(result?.files) ? result.files : [];
    return files
      .filter((item): item is string => typeof item === "string")
      .map((path) => ({ path }));
  }

  async listSkills(projectRoot?: string): Promise<SkillSummary[]> {
    const result = (await host.call("skill.list", {
      project_root: projectRoot ?? this.projectRoot,
    })) as unknown as { skills?: SkillSummary[] };
    return Array.isArray(result?.skills) ? result.skills : [];
  }

  async readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
    tailBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    return (await host.call("cas.read", {
      blake3,
      offset: offset ?? null,
      max_bytes: maxBytes ?? null,
      tail_bytes: tailBytes ?? null,
    })) as unknown as ReadCasBlobResponse;
  }

  async putCasBlob(req: PutCasBlobRequest): Promise<PutCasBlobResponse> {
    const payload: Record<string, unknown> = {
      content_type: req.content_type,
      filename: req.filename ?? null,
    };
    if (req.data_base64 !== undefined) {
      assertCasBlobSize(req.data_base64);
      payload.data_base64 = req.data_base64;
    } else if (typeof req.local_path === "string" && req.local_path.length > 0) {
      payload.local_path = req.local_path;
    } else {
      throw new Error("putCasBlob requires data_base64 or local_path");
    }
    return (await host.call("cas.put", payload)) as unknown as PutCasBlobResponse;
  }

  async requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse> {
    return (await host.call("frame.ticket", {
      thread_id: threadId,
      surface_id: surfaceId,
    })) as unknown as FrameTicketResponse;
  }

  async renderMermaid(
    source: string,
    width: number,
  ): Promise<MermaidRenderResult | null> {
    const result = (await host.call("markdown.mermaid", {
      source,
      width,
      channel: "ascii",
    })) as unknown as MermaidRenderResult;
    return result ?? null;
  }

  async subscribe(
    fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    // ~keep 每次订阅绑定代次；旧订阅卸载只清理自身监听，绝不污染后续线程订阅。
    let active = true;
    const offFact = host.on("host.fact", (env: unknown) => {
      if (!active) return;
      const envelope = env as FactEnvelope;
      if (envelope && envelope.thread_id && envelope.thread_id !== threadId) return;
      handlers.onFact(envelope);
    });
    const offDelta = host.on("host.delta", (delta: unknown) => {
      if (!active) return;
      const value = delta as EphemeralDelta;
      const deltaThread = (value as { thread_id?: string }).thread_id;
      if (deltaThread && deltaThread !== threadId) return;
      handlers.onDelta(value);
    });
    const offConnection = host.on("host.connection", (value: unknown) => {
      if (!active) return;
      const payload = value as { state?: string; thread_id?: string } | null;
      const state = payload?.state;
      if (payload?.thread_id && payload.thread_id !== threadId) return;
      if (state === "connected" || state === "reconnecting" || state === "disconnected") {
        handlers.onConnectionState?.(state);
      }
    });
    try {
      await host.call("stream.subscribe", {
        from_global_seq: fromGlobalSeq,
        thread_id: threadId,
        include_ephemeral: true,
      });
      handlers.onConnectionState?.("connected");
    } catch (err) {
      active = false;
      offFact();
      offDelta();
      offConnection();
      throw err;
    }
    return () => {
      active = false;
      offFact();
      offDelta();
      offConnection();
    };
  }
}

class WebSocketTransport implements HostTransport {
  readonly mode = "web-ws" as const;
  readonly projectRoot = ".";
  private ws: WebSocket | null = null;
  private connectingWs: WebSocket | null = null;
  private disposed = false;
  private nextReq = 1;
  private principal: Principal = DEFAULT_ADMIN_PRINCIPAL;
  private inviteToken: string | null = null;
  private bearerToken: string | null = null;
  private pending = new Map<
    string,
    {
      resolve: (v: unknown) => void;
      reject: (e: Error) => void;
      timer: ReturnType<typeof setTimeout>;
    }
  >();
  private readyPromise: Promise<void> | null = null;
  private subscription: {
    threadId: string;
    handlers: StreamHandlers;
    generation: number;
  } | null = null;
  private subscriptionGeneration = 0;
  private lastSeenSeq = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private reconnectAttempt = 0;

  private resetConnection(reason: string): void {
    this.ws = null;
    this.connectingWs = null;
    this.readyPromise = null;
    const err = new Error(reason);
    for (const waiter of this.pending.values()) {
      clearTimeout(waiter.timer);
      waiter.reject(err);
    }
    this.pending.clear();
    if (!this.disposed && this.subscription) {
      this.subscription.handlers.onConnectionState?.("reconnecting");
      this.scheduleReconnect();
    }
  }

  close(): void {
    this.disposed = true;
    this.subscription = null;
    this.subscriptionGeneration += 1;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    const openWs = this.ws;
    const pendingWs = this.connectingWs;
    this.ws = null;
    this.connectingWs = null;
    this.readyPromise = null;
    const err = new Error("transport closed");
    for (const waiter of this.pending.values()) {
      clearTimeout(waiter.timer);
      waiter.reject(err);
    }
    this.pending.clear();
    try {
      openWs?.close();
    } catch {
      // ~keep 旧连接已失效时关闭异常无需处理，避免中断清理流程。
    }
    if (pendingWs && pendingWs !== openWs) {
      try {
        pendingWs.close();
      } catch {
        // ~keep 旧连接已失效时关闭异常无需处理，避免中断清理流程。
      }
    }
  }

  private scheduleReconnect(): void {
    if (this.disposed || this.reconnectTimer || !this.subscription) return;
    const delay = Math.min(5_000, 250 * 2 ** Math.min(this.reconnectAttempt, 4));
    this.reconnectAttempt += 1;
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      void this.reconnect();
    }, delay);
  }

  private async resubscribe(): Promise<void> {
    const subscription = this.subscription;
    if (!subscription || this.disposed) return;
    const result = await this.rpc<{ subscribed: boolean; active_presences?: PresenceEntry[] }>({
      method: "subscribe_facts",
      from_global_seq: this.lastSeenSeq,
      thread_id: subscription.threadId,
      include_ephemeral: true,
    });
    if (this.subscription?.generation !== subscription.generation) return;
    this.reconnectAttempt = 0;
    if (result?.active_presences) {
      subscription.handlers.onPresenceSnapshot?.(result.active_presences);
    }
    subscription.handlers.onConnectionState?.("connected");
  }

  private async reconnect(): Promise<void> {
    if (this.disposed || !this.subscription) return;
    try {
      await this.ensureConnected();
      await this.resubscribe();
    } catch {
      if (!this.disposed) {
        this.subscription?.handlers.onConnectionState?.("reconnecting");
        this.scheduleReconnect();
      }
    }
  }

  private ensureConnected(): Promise<void> {
    if (this.disposed) {
      return Promise.reject(new Error("transport closed"));
    }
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
        if (this.disposed) throw new Error("transport closed");
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(wsUrl);
          this.connectingWs = ws;
          let settled = false;
          let authRequestId: string | null = null;
          const isCurrent = () => this.ws === ws || this.connectingWs === ws;
          const fail = (message: string) => {
            if (isCurrent()) {
              this.resetConnection(message);
            }
            if (!settled) {
              settled = true;
              reject(new Error(message));
            }
          };
          const finishOpen = () => {
            if (settled) return;
            if (this.disposed || this.connectingWs !== ws) {
              settled = true;
              try {
                ws.close();
              } catch {
                // ~keep 被新连接取代的旧 socket 关闭异常无需处理，继续拒绝旧握手。
              }
              reject(new Error("websocket superseded"));
              return;
            }
            settled = true;
            this.connectingWs = null;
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
            if (isCurrent()) {
              this.resetConnection("websocket closed");
            }
            if (!settled) {
              settled = true;
              reject(new Error("websocket closed before open"));
            }
          };
          ws.onmessage = (ev) => {
            if (this.ws !== ws && this.connectingWs !== ws) return;
            let frame: HostFrame;
            try {
              frame = JSON.parse(String(ev.data)) as HostFrame;
            } catch {
              return;
            }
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
              clearTimeout(waiter.timer);
              if (frame.ok) {
                waiter.resolve(frame.result);
              } else {
                waiter.reject(new Error(frame.error ?? "host rpc failed"));
              }
            } else if (frame.frame === "fact") {
              const subscription = this.subscription;
              if (!subscription) return;
              if (frame.envelope.thread_id !== subscription.threadId) return;
              this.lastSeenSeq = Math.max(this.lastSeenSeq, frame.envelope.global_seq);
              subscription.handlers.onFact(frame.envelope);
            } else if (frame.frame === "delta") {
              const subscription = this.subscription;
              if (!subscription) return;
              const deltaThread = (frame.delta as { thread_id?: string }).thread_id;
              if (deltaThread && deltaThread !== subscription.threadId) return;
              subscription.handlers.onDelta(frame.delta);
            }
          };
        });
      } catch (err) {
        if (!this.disposed) {
          this.resetConnection(err instanceof Error ? err.message : "websocket bootstrap failed");
        }
        throw err;
      }
    })();
    return this.readyPromise;
  }

  private async rpc<T>(request: Record<string, unknown>): Promise<T> {
    await this.ensureConnected();
    const ws = this.ws;
    if (!ws || ws.readyState !== WebSocket.OPEN) {
      throw new Error("websocket not open");
    }
    const request_id = `web_${this.nextReq++}`;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        if (!this.pending.delete(request_id)) return;
        reject(new Error("host rpc timed out"));
      }, 30_000);
      this.pending.set(request_id, {
        resolve: (v) => resolve(v as T),
        reject,
        timer,
      });
      try {
        ws.send(JSON.stringify({ request_id, request }));
      } catch (err) {
        this.pending.delete(request_id);
        clearTimeout(timer);
        reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  }

  attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    return this.rpc<AttachThreadResponse>({
      method: "open_or_attach_thread",
      project_root: projectRoot,
      session_id: sessionId ?? null,
      thread_id: threadId ?? null,
    });
  }

  async listThreads(projectRoot?: string): Promise<ThreadSummary[]> {
    const result = await this.rpc<{ threads?: ThreadSummary[] }>({
      method: "list_threads",
      project_root: projectRoot ?? null,
    });
    return Array.isArray(result?.threads) ? result.threads : [];
  }

  createThread(req: CreateThreadRequest): Promise<AttachThreadResponse> {
    return this.rpc<AttachThreadResponse>({
      method: "create_thread",
      project_root: req.project_root,
      worktree_path: req.worktree_path ?? null,
      session_id: req.session_id ?? null,
      parent_thread_id: req.parent_thread_id ?? null,
      fork_at_seq: req.fork_at_seq ?? null,
      title: req.title ?? null,
      initial_goal: req.initial_goal ?? null,
      model_id: req.model_id ?? null,
      profile_name: req.profile_name ?? null,
    });
  }

  async submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void> {
    await this.rpc({
      method: "submit_input",
      thread_id: threadId,
      content,
      attachments: attachments ?? [],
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

  listModels(threadId?: string): Promise<ListModelsResponse> {
    return this.rpc<ListModelsResponse>({
      method: "list_models",
      thread_id: threadId ?? null,
    });
  }

  switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse> {
    const payload: Record<string, unknown> = {
      method: "switch_model",
      thread_id: req.thread_id,
      model_id: req.model_id,
      profile_name: req.profile_name ?? null,
      mode: req.mode ?? null,
      dry_run: req.dry_run ?? false,
    };
    if (req.reasoning_effort !== undefined) {
      payload.reasoning_effort = req.reasoning_effort;
    }
    return this.rpc<SwitchModelResponse>(payload);
  }

  compactEpoch(threadId: string, instructions?: string): Promise<CompactEpochResponse> {
    return this.rpc<CompactEpochResponse>({
      method: "compact_epoch",
      thread_id: threadId,
      instructions: instructions ?? null,
    });
  }

  async listProjectFiles(req: ListProjectFilesRequest): Promise<ProjectFileEntry[]> {
    const result = await this.rpc<{ files?: unknown[] }>({
      method: "list_project_files",
      thread_id: req.thread_id ?? null,
      project_root: req.project_root ?? null,
      query: req.query ?? null,
      limit: req.limit ?? null,
    });
    const files = Array.isArray(result?.files) ? result.files : [];
    return files
      .filter((item): item is string => typeof item === "string")
      .map((path) => ({ path }));
  }

  async listSkills(projectRoot?: string): Promise<SkillSummary[]> {
    const result = await this.rpc<{ skills?: SkillSummary[] }>({
      method: "list_skills",
      project_root: projectRoot ?? null,
    });
    return Array.isArray(result?.skills) ? result.skills : [];
  }

  readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
    tailBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    return this.rpc<ReadCasBlobResponse>({
      method: "read_cas_blob",
      blake3,
      offset: offset ?? null,
      max_bytes: maxBytes ?? null,
      tail_bytes: tailBytes ?? null,
    });
  }

  async putCasBlob(req: PutCasBlobRequest): Promise<PutCasBlobResponse> {
    if (typeof req.local_path === "string" && req.local_path.length > 0) {
      throw new Error("web putCasBlob does not accept local_path");
    }
    if (typeof req.data_base64 !== "string" || req.data_base64.length === 0) {
      throw new Error("web putCasBlob requires data_base64");
    }
    assertCasBlobSize(req.data_base64);
    return this.rpc<PutCasBlobResponse>({
      method: "put_cas_blob",
      data_base64: req.data_base64,
      content_type: req.content_type,
      filename: req.filename ?? null,
    });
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

  async renderMermaid(
    source: string,
    width: number,
  ): Promise<MermaidRenderResult | null> {
    return this.rpc<MermaidRenderResult>({
      method: "markdown_mermaid",
      source,
      width,
      channel: "svg",
    });
  }

  async subscribe(
    fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    const previous = this.subscription;
    const generation = ++this.subscriptionGeneration;
    this.subscription = { threadId, handlers, generation };
    this.lastSeenSeq = fromGlobalSeq;
    if (previous && previous.generation !== generation) {
      // ~keep 切换线程/重订阅时旧处理器立即失效，避免旧线程的回调跨代污染。
    }
    const result = await this.rpc<{ subscribed: boolean; active_presences?: PresenceEntry[] }>({
      method: "subscribe_facts",
      from_global_seq: fromGlobalSeq,
      thread_id: threadId,
      include_ephemeral: true,
    });
    if (this.subscription?.generation !== generation) {
      return () => {};
    }
    this.reconnectAttempt = 0;
    if (result?.active_presences) {
      handlers.onPresenceSnapshot?.(result.active_presences);
    }
    handlers.onConnectionState?.("connected");
    return () => {
      if (this.subscription?.generation === generation) {
        this.subscription = null;
        this.subscriptionGeneration += 1;
        if (this.reconnectTimer) {
          clearTimeout(this.reconnectTimer);
          this.reconnectTimer = null;
        }
      }
    };
  }
}

// ~keep 无头 nsh test 与离线预览用内存传输，支持测试直接注入外部 FactEnvelope 验证多端同步与去重。
export class MemoryMockTransport implements HostTransport {
  readonly mode = "mock" as const;
  readonly projectRoot = "~/Projects/xylitol";
  private handlers: StreamHandlers | null = null;
  private subscriptionToken = 0;
  private seq = 10;
  private principal: Principal;
  private surfaces = new Map<string, SurfacePayload>();
  private surfacesLoaded = false;
  private blobs = new Map<string, string>();
  private threads = new Map<string, ThreadProjection>();
  private threadCounter = 1;
  private models: ModelCatalogView[] = [];
  private activeModelId = "neutral";
  private activeReasoningEffort: string | null = null;
  private currentThreadId = "th_local_1";

  constructor(principal?: Principal) {
    this.principal = principal ?? DEFAULT_ADMIN_PRINCIPAL;
    this.models = MemoryMockTransport.defaultModels();
  }

  private static defaultModels(): ModelCatalogView[] {
    return [
      {
        model_id: "neutral",
        display_name: "Neutral",
        provider_name: "mock",
        profile_name: "default",
        context_window: 128_000,
        max_output_tokens: 8_192,
        reasoning_levels: ["low", "medium", "high"],
        available: true,
        unavailable_reason: null,
        matches_active_tool_manifest: true,
        modalities: { image: true, pdf: false, audio: false, video: false },
      },
      {
        model_id: "alt-model",
        display_name: "Alt Model",
        provider_name: "mock",
        profile_name: "default",
        context_window: 64_000,
        max_output_tokens: 4_096,
        reasoning_levels: [],
        available: true,
        unavailable_reason: null,
        matches_active_tool_manifest: false,
        modalities: { image: false, pdf: false, audio: false, video: false },
      },
    ];
  }

  private baseThread(threadId: string, projectRoot: string): ThreadProjection {
    return {
      thread_id: threadId,
      session_id: "sess_local_1",
      project_root: projectRoot,
      status: "idle",
      head_thread_seq: this.seq,
      active_epoch_id: "ep_1",
      total_input_tokens: 12_400,
      total_output_tokens: 3_200,
      total_cached_tokens: 8_000,
      total_cost_micros: 0,
      title: "nsh 跨端主干",
    };
  }

  private remember(thread: ThreadProjection): ThreadProjection {
    this.threads.set(thread.thread_id, thread);
    this.currentThreadId = thread.thread_id;
    return thread;
  }

  private emitFactPayload(
    threadId: string,
    factType: string,
    payload: FactEnvelope["payload"],
    correlationId = "corr_mock",
    idempotencyKey?: string,
  ): void {
    this.emitFact({
      global_seq: ++this.seq,
      thread_id: threadId,
      thread_seq: this.seq,
      fact_id: `fact_${this.seq}`,
      fact_type: factType,
      schema_version: 1,
      correlation_id: correlationId,
      idempotency_key: idempotencyKey,
      created_at_ms: Date.now(),
      payload,
    });
  }

  async attachThread(
    projectRoot: string,
    _sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    await this.ensureSurfacesLoaded();
    const existing = threadId ? this.threads.get(threadId) : undefined;
    if (existing) {
      this.currentThreadId = existing.thread_id;
      return {
        thread: existing,
        active_epoch: null,
        pending_decisions: [],
        active_reasoning_effort: this.activeReasoningEffort,
      };
    }
    if (threadId) {
      const created = this.remember(this.baseThread(threadId, projectRoot));
      return { thread: created, active_epoch: null, pending_decisions: [] };
    }
    const thread = this.remember(this.baseThread("th_local_1", projectRoot));
    return {
      thread,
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
      active_reasoning_effort: this.activeReasoningEffort,
    };
  }

  async listThreads(projectRoot?: string): Promise<ThreadSummary[]> {
    const root = projectRoot ?? this.projectRoot;
    const rows = Array.from(this.threads.values()).map((thread) => ({
      thread_id: thread.thread_id,
      session_id: thread.session_id ?? null,
      project_root: thread.project_root,
      parent_thread_id: null,
      status: thread.status,
      head_thread_seq: thread.head_thread_seq,
      active_model_id: this.activeModelId,
      title: thread.title ?? null,
      updated_at_ms: Date.now(),
    }));
    if (rows.length > 0) return rows;
    return [
      {
        thread_id: "th_local_1",
        session_id: "sess_local_1",
        project_root: root,
        parent_thread_id: null,
        status: "idle",
        head_thread_seq: this.seq,
        active_model_id: this.activeModelId,
        title: "nsh 跨端主干",
        updated_at_ms: Date.now(),
      },
    ];
  }

  async createThread(req: CreateThreadRequest): Promise<AttachThreadResponse> {
    this.threadCounter += 1;
    const threadId = req.parent_thread_id ? `th_local_fork_${this.threadCounter}` : `th_local_${this.threadCounter}`;
    const thread = this.remember({
      ...this.baseThread(threadId, req.project_root),
      title: req.title ?? "新线程",
      head_thread_seq: req.fork_at_seq ?? 0,
    });
    return { thread, active_epoch: null, pending_decisions: [] };
  }

  async submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void> {
    const thread = this.threads.get(threadId) ?? this.remember(this.baseThread(threadId, this.projectRoot));
    thread.status = "running";
    this.emitFactPayload(threadId, "user.input_accepted", {
      kind: "user_input_accepted",
      content: { storage: "inline", text: content },
      attachments: attachments ?? [],
      source: "mock",
    }, "corr_mock", idempotencyKey);
    this.emitFactPayload(threadId, "tool.call_planned", {
      kind: "tool_call_planned",
      step_index: 1,
      tool_call_id: "tc_check",
      wire_name: "shell",
      arguments: { storage: "inline", text: '{"cmd":"just qa"}' },
    });
    this.emitFactPayload(threadId, "tool.call_completed", {
      kind: "tool_call_completed",
      tool_call_id: "tc_check",
      wire_name: "shell",
      is_error: false,
      output: { storage: "inline", text: "ok: 0 warnings" },
      exit_code: 0,
      duration_ms: 12,
    });
    this.emitFactPayload(threadId, "llm.call_committed", {
      kind: "llm_call_committed",
      step_index: 1,
      epoch_id: "ep_1",
      assistant_text: { storage: "inline", text: `已收到：${content}` },
      model_id: this.activeModelId,
    });
    this.emitFactPayload(threadId, "turn.completed", {
      kind: "turn_completed",
      total_steps: 1,
    });
    thread.status = "idle";
    thread.head_thread_seq = this.seq;
  }

  async cancelTurn(threadId: string): Promise<void> {
    const thread = this.threads.get(threadId);
    if (thread) thread.status = "idle";
    this.emitFactPayload(threadId, "turn.cancelled", {
      kind: "turn_cancelled",
      reason: "user_cancelled",
    });
  }

  async resolveDecision(
    decisionToken: string,
    outcome: DecisionOutcome,
    actor: string,
  ): Promise<void> {
    this.emitFactPayload("th_local_1", "decision.resolved", {
      kind: "decision_resolved",
      decision_token: decisionToken,
      tool_call_id: "tc_write_1",
      outcome,
      actor,
      reason: null,
    }, "corr_1");
  }

  async getSessionView(sessionId: string): Promise<SessionView> {
    return {
      session_id: sessionId,
      primary_thread_id: "th_local_1",
      thread_ids: Array.from(this.threads.keys()).length > 0 ? Array.from(this.threads.keys()) : ["th_local_1"],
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
    this.emitFactPayload(_threadId, "extension.fact", {
      kind: "extension_fact",
      namespace: "ui.surface",
      ext_type: "patch",
      data: next as unknown as Record<string, unknown>,
    });
    return next;
  }

  async listModels(threadId?: string): Promise<ListModelsResponse> {
    return {
      default_model_id: this.activeModelId,
      active_reasoning_effort: this.activeReasoningEffort,
      profiles: ["default"],
      models: this.models.map((model) => ({ ...model, reasoning_levels: [...model.reasoning_levels] })),
    };
  }

  async switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse> {
    const target = this.models.find((model) => model.model_id === req.model_id);
    const profileName = req.profile_name ?? target?.profile_name ?? "default";
    const levels = target?.reasoning_levels ?? [];
    if (req.reasoning_effort !== undefined && req.reasoning_effort !== "") {
      if (req.reasoning_effort !== null && !levels.includes(req.reasoning_effort)) {
        throw new Error(
          `invalid reasoning_effort \`${req.reasoning_effort}\`; expected one of [${levels.join(", ")}]`,
        );
      }
    }
    const previousModelId = this.activeModelId;
    const thread = this.threads.get(req.thread_id);
    const recommendedMode = target?.matches_active_tool_manifest === false ? "handoff" : "in_place";
    const running = thread ? thread.status !== "idle" : false;
    let effectiveReasoning = this.activeReasoningEffort;
    if (req.reasoning_effort === "") effectiveReasoning = null;
    else if (typeof req.reasoning_effort === "string") effectiveReasoning = req.reasoning_effort;
    if (!req.dry_run) {
      this.activeModelId = req.model_id;
      this.activeReasoningEffort = effectiveReasoning;
      if (!running && thread) thread.active_epoch_id = "ep_1";
    }
    return {
      thread_id: req.thread_id,
      forked_thread_id: null,
      previous_model_id: previousModelId,
      target_model_id: req.model_id,
      profile_name: profileName,
      active_reasoning_effort: effectiveReasoning,
      recommended_mode: recommendedMode,
      resolved_mode: running ? "auto" : req.mode && req.mode !== "auto" ? req.mode : recommendedMode,
      dry_run: req.dry_run ?? false,
      applied_immediately: !req.dry_run && !running,
      effective_at: running ? "next_turn" : req.dry_run ? "none" : "immediate",
      tool_manifest_changed: target?.matches_active_tool_manifest === false,
      cold_cache_est_tokens: 0,
    };
  }

  async compactEpoch(_threadId: string, _instructions?: string): Promise<CompactEpochResponse> {
    const summary =
      "已完成上下文整理，保留关键决策、约束、验证结果与下一步。";
    const usage = {
      input_tokens: 12_480,
      output_tokens: 420,
      cache_read_tokens: 8_200,
      cache_write_tokens: 0,
      cost_micros: 0,
    };
    const prefixHash = "a".repeat(64);
    const configHash = "c".repeat(64);
    const firstRoundUsage = {
      input_tokens: 6_000,
      output_tokens: 40,
      cache_read_tokens: 4_000,
      cache_write_tokens: 0,
      cost_micros: 0,
    };
    const finalRoundUsage = {
      input_tokens: 6_480,
      output_tokens: 380,
      cache_read_tokens: 4_200,
      cache_write_tokens: 0,
      cost_micros: 0,
    };
    const finalResponse = {
      model_id: this.activeModelId,
      provider_id: "mock",
      assistant_text: summary,
      reasoning: null,
      tool_calls: 0,
      usage: finalRoundUsage,
      finish_reason: "stop" as const,
    };
    const audit: CompactionAudit = {
      plugin_id: "xylitol.compaction.prefix_fork",
      plugin_version: "2",
      config_hash: configHash,
      prefix_hash: prefixHash,
      prefix_preserved: true,
      trigger: "manual",
      tool_policy: { mode: "deny_all" },
      model_id: this.activeModelId,
      source_model_id: this.activeModelId,
      provider_id: "mock",
      source_thread_id: _threadId,
      source_epoch_id: "ep_1",
      source_seq_start: 1,
      source_seq_end: this.seq,
      retained_user_turns: 3,
      instructions: _instructions ?? null,
      request: {
        fingerprint: { model_id: this.activeModelId },
        system_blocks: [
          "You are a coding agent working in XYlitol. Immutable workspace anchors are preserved in the original request prefix.",
        ],
        messages: [
          {
            role: "user",
            content: "保留的原始对话前缀：关键决策、精确路径与验证命令。",
          },
          {
            role: "user",
            content:
              "You are performing a CONTEXT CHECKPOINT COMPACTION. Create a handoff summary for another LLM that will resume the task.",
          },
        ],
        tools: [{ plugin_id: "mock", wire_name: "read", side_effect: "read_only" }],
        max_output_tokens: 4_096,
        temperature: null,
        immutable_prefix_messages: 1,
      },
      response: finalResponse,
      rounds: [
        {
          round: 1,
          request_max_output_tokens: 4_096,
          response: {
            model_id: this.activeModelId,
            provider_id: "mock",
            assistant_text: "",
            reasoning: null,
            tool_calls: 1,
            usage: firstRoundUsage,
            finish_reason: "tool_use",
          },
          tool_decisions: [
            {
              round: 1,
              tool_call_id: "tc_mock_read",
              wire_name: "read",
              side_effect: "read_only",
              decision: "denied_by_policy",
              code: "compaction_mode_tool_unavailable",
              error: "Tool `read` is unavailable in compaction mode under deny_all.",
            },
          ],
          review: null,
        },
        {
          round: 2,
          request_max_output_tokens: 4_096,
          response: finalResponse,
          tool_decisions: [],
          review: { decision: "accept", detail: null },
        },
      ],
      total_usage: usage,
      tool_calls_requested: 1,
      tool_calls_denied: 1,
      tool_calls_executed: 0,
      tool_rounds: 1,
      review_retries: 0,
      tokens_before_estimate: 12_000,
      tokens_after_estimate: 3_400,
      approximate_ratio: 0.283,
      approximate: true,
      shrink_proof: true,
      shrink_proof_applicable: true,
      guarantees: [
        "摘要分叉保留当前请求的 system、工具目录与消息前缀，只在尾部追加压缩指令。",
        "压缩模式工具调用由 Harness 工具门最终裁决；默认拒绝全部工具，不产生主线程工具事实或文件副作用。",
        "旧纪元事实只做遮蔽，原始事实与交接正文写入账本与 CAS。",
        "ContextEpochCompacted 与 ContextEpochOpened 在同一事务提交。",
        "摘要调用失败时当前纪元保持不变，可安全重试。",
      ],
    };
    const auditJson = JSON.stringify(audit);
    const auditHash = fakeBlake3(`application/json:${auditJson}`);
    this.blobs.set(auditHash, auditJson);
    const handoffText = `# Epoch Compaction Handoff\n\n<compacted-summary>\n${summary}\n</compacted-summary>\n`;
    const handoffHash = fakeBlake3(`text/markdown:${handoffText}`);
    this.blobs.set(handoffHash, handoffText);
    const handoffRef = {
      blake3: handoffHash,
      byte_len: utf8ByteLength(handoffText),
      preview: handoffText.slice(0, 64),
      content_type: "text/markdown",
      truncated: handoffText.length > 64,
    };
    const rollup = {
      goal: "继续当前任务",
      progress: [],
      decisions: [],
      verifications: [],
      open_questions: [],
      extensions: {
        "xylitol.compaction": {
          plugin_id: "xylitol.compaction.prefix_fork",
          plugin_version: "2",
          policy_id: "xylitol.compaction.prefix_fork",
          config_hash: configHash,
          prefix_hash: prefixHash,
          prefix_preserved: true,
          trigger: "manual",
          tool_policy: { mode: "deny_all" },
          tool_calls_requested: 1,
          tool_calls_denied: 1,
          tool_calls_executed: 0,
          tool_rounds: 1,
          review_retries: 0,
          model_id: this.activeModelId,
          summary_model_id: this.activeModelId,
          source_model_id: this.activeModelId,
          tokens_before: 12_000,
          tokens_after: 3_400,
          tokens_approximate: true,
          ratio: 0.283,
          retained_user_turns: 3,
          summary_preview: summary,
          summary_truncated: false,
          usage,
          usage_exact: true,
          audit_cas_ref: auditHash,
          retryable: true,
        },
      },
    };
    this.emitFactPayload(
      _threadId,
      "context_epoch_compacted",
      {
        kind: "context_epoch_compacted",
        closed_epoch_id: "ep_1",
        end_seq: this.seq,
        strategy: "summary_and_rehydrate",
        handoff_cas_ref: handoffRef,
        tokens_before: 12_000,
        tokens_after: 3_400,
      },
    );
    this.emitFactPayload(
      _threadId,
      "context_epoch_opened",
      {
        kind: "context_epoch_opened",
        epoch_id: "ep_2",
        epoch_index: 2,
        model_id: this.activeModelId,
        start_seq: this.seq + 1,
        rollup,
        handoff_cas_ref: handoffRef,
        open_reason: "compacted",
      },
    );
    return {
      closed_epoch_id: "ep_1",
      new_epoch_id: "ep_2",
      tokens_before: 12_000,
      tokens_after: 3_400,
      tokens_approximate: true,
      ratio: 0.283,
      retained_user_turns: 3,
      summary_preview: summary,
      summary_truncated: false,
      usage,
      plugin_id: "xylitol.compaction.prefix_fork",
      plugin_version: "2",
      handoff_cas_ref: handoffHash,
      audit_cas_ref: auditHash,
    };
  }

  async listProjectFiles(req: ListProjectFilesRequest): Promise<ProjectFileEntry[]> {
    const files = [
      "app/src/App.tsx",
      "app/src/store.ts",
      "app/src/transport.ts",
      "crates/xylitol-cli/src/bridge.rs",
      "crates/xylitol-host/src/protocol.rs",
      "justfile",
    ];
    const query = (req.query ?? "").trim().toLowerCase();
    const filtered = query ? files.filter((path) => path.toLowerCase().includes(query)) : files;
    const limit = typeof req.limit === "number" && req.limit > 0 ? req.limit : filtered.length;
    return filtered.slice(0, limit).map((path) => ({ path }));
  }

  async listSkills(_projectRoot?: string): Promise<SkillSummary[]> {
    return [
      {
        name: "xylitol-dev",
        description: "仓库团队开发规范总入口",
        path: ".agents/skills/xylitol-dev/SKILL.md",
      },
    ];
  }

  async readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
    tailBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    const blob = this.blobs.get(blake3) ?? "";
    const byteLen = utf8ByteLength(blob);
    const cap = Math.max(1, maxBytes ?? 65_536);
    const effectiveOffset =
      typeof tailBytes === "number" && tailBytes > 0
        ? Math.max(0, byteLen - Math.min(tailBytes, cap))
        : (offset ?? 0);
    const slice = utf8Slice(blob, effectiveOffset, cap);
    return {
      blake3,
      content: slice.text,
      is_utf8: true,
      byte_len: byteLen,
      offset: slice.start,
      truncated: slice.start + utf8ByteLength(slice.text) < byteLen,
    };
  }

  async putCasBlob(req: PutCasBlobRequest): Promise<PutCasBlobResponse> {
    let text = "";
    if (typeof req.data_base64 === "string") {
      assertCasBlobSize(req.data_base64);
      text = decodeBase64(req.data_base64);
    } else if (typeof req.local_path === "string") {
      text = `mock://${req.local_path}`;
    } else {
      throw new Error("putCasBlob requires data_base64 or local_path");
    }
    const blake3 = fakeBlake3(`${req.content_type}:${text}`);
    this.blobs.set(blake3, text);
    return {
      cas_ref: {
        blake3,
        byte_len: utf8ByteLength(text),
        preview: text.slice(0, 64),
        content_type: req.content_type,
        truncated: text.length > 64,
      },
    };
  }

  async requestFrameTicket(threadId: string, surfaceId: string): Promise<FrameTicketResponse> {
    return {
      frame_url: `mock://surface/${encodeURIComponent(threadId)}/${encodeURIComponent(surfaceId)}`,
    };
  }

  async renderMermaid(
    source: string,
    width: number,
  ): Promise<MermaidRenderResult | null> {
    return { lines: renderMermaidAscii(source, width), svg: null };
  }

  async subscribe(
    _fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    const token = ++this.subscriptionToken;
    let active = true;
    const filtered: StreamHandlers = {
      ...handlers,
      onFact: (env) => {
        if (!active) return;
        if (env && env.thread_id && env.thread_id !== threadId) return;
        handlers.onFact(env);
      },
      onDelta: (delta) => {
        if (!active) return;
        const deltaThread = (delta as { thread_id?: string }).thread_id;
        if (deltaThread && deltaThread !== threadId) return;
        handlers.onDelta(delta);
      },
    };
    this.handlers = filtered;
    handlers.onPresenceSnapshot?.([
      {
        client_id: `${this.principal.actor_id}@mock`,
        client_kind: `mock:${this.principal.role}`,
        actor_id: this.principal.actor_id,
        role: this.principal.role,
        thread_id: threadId,
      },
    ]);
    handlers.onConnectionState?.("connected");
    return () => {
      if (token === this.subscriptionToken) {
        active = false;
        this.handlers = null;
      }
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
