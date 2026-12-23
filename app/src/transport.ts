// ~keep
// 同源双传输封装：内嵌 TUI 经 nsh/host 6 动词直通 UDS，浏览器 Web 经同源 /ws 复用同一套 HostFrame，
// 无头 nsh test 注入 MemoryMockTransport 保持确定性。

import { host } from "nsh";
import type {
  AttachThreadResponse,
  DecisionOutcome,
  EphemeralDelta,
  FactEnvelope,
  HostFrame,
  McpServerStatus,
  SessionView,
} from "./protocol";

export interface StreamHandlers {
  onFact: (env: FactEnvelope) => void;
  onDelta: (delta: EphemeralDelta) => void;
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
  subscribe(fromGlobalSeq: number, threadId: string, handlers: StreamHandlers): Promise<() => void>;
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
        const resp = await fetch("/api/bootstrap", { cache: "no-store" });
        if (!resp.ok) {
          throw new Error(`bootstrap failed: ${resp.status}`);
        }
        const boot = (await resp.json()) as { ws_url: string; token: string };
        const url = `${boot.ws_url}?token=${encodeURIComponent(boot.token)}`;
        await new Promise<void>((resolve, reject) => {
          const ws = new WebSocket(url);
          let settled = false;
          ws.onopen = () => {
            settled = true;
            this.ws = ws;
            resolve();
          };
          ws.onerror = () => {
            this.resetConnection("websocket connection failed");
            if (!settled) {
              settled = true;
              reject(new Error("websocket connection failed"));
            }
          };
          ws.onclose = () => {
            this.resetConnection("websocket closed");
            if (!settled) {
              settled = true;
              reject(new Error("websocket closed before open"));
            }
          };
          ws.onmessage = (ev) => {
            const frame = JSON.parse(String(ev.data)) as HostFrame;
            if (frame.frame === "response") {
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

  async subscribe(
    fromGlobalSeq: number,
    threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    this.handlers = handlers;
    await this.rpc({
      method: "subscribe_facts",
      from_global_seq: fromGlobalSeq,
      thread_id: threadId,
      include_ephemeral: true,
    });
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

  async attachThread(projectRoot: string): Promise<AttachThreadResponse> {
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

  async subscribe(
    _fromGlobalSeq: number,
    _threadId: string,
    handlers: StreamHandlers,
  ): Promise<() => void> {
    this.handlers = handlers;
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
}
