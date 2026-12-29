// ~keep
// 视口 cells 测试夹具：按 Storage 场景注入确定性 Store 事实，统一挂载真实 App 外壳。

import { effect, mount, signal, Storage, Text, View } from "nsh";
import type {
  AttachThreadResponse,
  EphemeralDelta,
  FactEnvelope,
  FactPayload,
  PendingDecisionProjection,
  SurfacePayload,
} from "../protocol";
import { App } from "../App";
import { createAppStore, FRAME_TICKET_TTL_MS, type AppStore } from "../store";
import { MemoryMockTransport } from "../transport";
import { Icon, TreeView, type IconName } from "../ui";

export const VIEWPORT_FIXTURE_IDS = {
  root: "viewport-fixture-root",
  icons: "viewport-fixture-icons",
} as const;

export const VIEWPORT_SCENARIO_STORAGE_KEY = "xylitol.test.viewport-scenario";

const FIXTURE_THREAD = "th_viewport";
const BASE_TIME = 1_700_000_000_000;
const BIG_CAS_BLAKE3 = "c".repeat(64);
const BIG_CAS_BYTE_LEN = 70 * 1024;

const CORE_PUA_ICONS: readonly IconName[] = Object.freeze([
  "brand",
  "check",
  "error",
  "running",
  "file",
  "skill",
  "branch",
  "alert",
  "mcp",
  "prompt",
]);

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: FIXTURE_THREAD,
    thread_seq: seq,
    fact_id: `fact_viewport_${seq}`,
    fact_type: "viewport.fixture",
    schema_version: 1,
    correlation_id: "corr_viewport",
    created_at_ms: BASE_TIME + seq,
    payload,
  };
}

function delta(payload: EphemeralDelta): EphemeralDelta {
  return payload;
}

class ViewportTransport extends MemoryMockTransport {
  constructor(
    private readonly running: boolean = false,
    private readonly scenario: string = "pty",
  ) {
    super();
  }

  async attachThread(projectRoot: string): Promise<AttachThreadResponse> {
    const pending_decisions: PendingDecisionProjection[] =
      this.scenario === "cards-overlay"
        ? [
            {
              decision_token: "dec_vis",
              thread_id: FIXTURE_THREAD,
              tool_call_id: null,
              request_fact_id: "fact_decision_vis",
              correlation_id: "corr_vis",
              policy_hash: "policy_vis",
              request_kind: "tool_execution",
              request_summary: { command: "just app-test", risk_level: "low" },
              status: "pending",
              expires_at_ms: Date.now() + 60_000,
              created_at_ms: Date.now(),
            },
          ]
        : [];
    return {
      thread: {
        thread_id: FIXTURE_THREAD,
        session_id: "sess_viewport",
        project_root: projectRoot,
        status: this.running ? "running" : "idle",
        head_thread_seq: 0,
        active_epoch_id: null,
        total_input_tokens: 12_400,
        total_output_tokens: 3_200,
        total_cached_tokens: 8_000,
        total_cost_micros: 0,
        title: "视口回归线程",
      },
      active_epoch: null,
      pending_decisions,
    };
  }

  async renderMermaid(source: string): Promise<{ lines: string[] | null; svg?: string | null } | null> {
    if (source.includes("FAIL")) return { lines: null, svg: null };
    return {
      lines: ["[A]──▶[B]"],
      svg: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 40"><rect width="120" height="40" fill="none"/></svg>',
    };
  }

  async submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: Parameters<MemoryMockTransport["submitInput"]>[3],
  ): Promise<void> {
    if (!this.running) {
      await super.submitInput(threadId, content, idempotencyKey, attachments);
      return;
    }
    const seq = Date.now();
    this.emitFact({
      global_seq: seq,
      thread_id: threadId,
      thread_seq: seq,
      fact_id: `fact_pty_${seq}`,
      fact_type: "viewport.fixture",
      schema_version: 1,
      correlation_id: "corr_viewport",
      created_at_ms: seq,
      payload: {
        kind: "user_input_accepted",
        content: { storage: "inline", text: content },
        attachments,
        source: "tui",
      },
    });
  }
}

function seedConversation(store: AppStore): void {
  store.applyFact(
    envelope(1, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "检查 DiffView 与 Dock 在 80/100/120 列下的布局" },
      source: "ui",
    }),
  );
  store.applyFact(
    envelope(2, {
      kind: "tool_call_planned",
      step_index: 0,
      tool_call_id: "tc_big_cas",
      wire_name: "bash",
      side_effect: "external_side_effect",
      arguments: { storage: "inline", text: '{"command":"just app-test"}' },
    }),
  );
  store.applyFact(
    envelope(3, {
      kind: "tool_call_completed",
      tool_call_id: "tc_big_cas",
      wire_name: "bash",
      is_error: false,
      output: {
        storage: "cas",
        blake3: BIG_CAS_BLAKE3,
        byte_len: BIG_CAS_BYTE_LEN,
        preview: "big output preview",
        content_type: "text/plain",
        truncated: true,
      },
      exit_code: 0,
      duration_ms: 120,
    }),
  );
  store.applyFact(
    envelope(4, {
      kind: "llm_call_committed",
      step_index: 0,
      epoch_id: "ep_viewport",
      model_id: "neutral",
      assistant_text: { storage: "inline", text: "历史回复：布局检查完成" },
      reasoning: { storage: "inline", text: "核对 80/100/120 列边界" },
      finish_reason: { reason: "stop" },
    }),
  );
  store.applyFact(
    envelope(5, {
      kind: "tool_call_planned",
      step_index: 1,
      tool_call_id: "tc_diff",
      wire_name: "edit",
      side_effect: "project_write",
      arguments: {
        storage: "inline",
        text: JSON.stringify({
          path: "app/src/components/Footer.tsx",
          old_string: "let width = 80;\nlet dock = false;",
          new_string: "let width = 120;\nlet dock = true;",
        }),
      },
    }),
  );
  store.applyFact(
    envelope(6, {
      kind: "tool_call_completed",
      tool_call_id: "tc_diff",
      wire_name: "edit",
      is_error: false,
      output: { storage: "inline", text: "已更新" },
      duration_ms: 9,
    }),
  );
  store.applyDelta(
    delta({
      kind: "assistant_text_delta",
      thread_id: FIXTURE_THREAD,
      correlation_id: "corr_viewport",
      step_index: 1,
      delta: "实时输出处理中",
    }),
  );
  store.applyDelta(
    delta({
      kind: "task_heartbeat",
      thread_id: FIXTURE_THREAD,
      correlation_id: "corr_viewport",
      phase: "tool",
      elapsed_ms: 2500,
    }),
  );
}

function TreeStrip() {
  const expanded = signal(["root"]);
  const selected = signal("child");
  return (
    <View class="flex-1 p-2" style={{ height: 160 }}>
      <TreeView
        testID="viewport-tree-fixture"
        items={[
          {
            id: "root",
            label: "根节点",
            children: [{ id: "child", label: "子节点" }],
          },
        ]}
        selected={selected()}
        expanded={expanded()}
        accessibilityLabel="视口树夹具"
        onSelectedChange={(id) => selected.set(id)}
        onExpandedChange={(ids) => expanded.set(ids)}
      />
    </View>
  );
}

function IconStrip() {
  return (
    <View testID={VIEWPORT_FIXTURE_IDS.icons} class="flex-row">
      <Each of={CORE_PUA_ICONS} key={(name) => name}>
        {(name) => (
          <View class="flex-row">
            <Text>A</Text>
            <Icon name={name()} />
            <Text>B</Text>
          </View>
        )}
      </Each>
    </View>
  );
}

async function mountScenario(): Promise<void> {
  const raw = await Storage.getItem(VIEWPORT_SCENARIO_STORAGE_KEY);
  const scenario = raw ?? "pty";
  const running = scenario === "pty";
  const store = createAppStore(new ViewportTransport(running, scenario));
  store.thread.update((current) => ({ ...current, thread_id: FIXTURE_THREAD }));

  if (scenario === "icons") {
    store.dispatchNav({ type: "OPEN_THREAD" });
  } else if (scenario === "tree") {
    // ~keep 树形视觉断言独立场景：不注入对话，仅渲染展开的 TreeView。
  } else if (scenario === "pty") {
    const surface: SurfacePayload = {
      surface_id: "surf_pty",
      kind: "html",
      schema_version: 1,
      revision: 1,
      title: "PTY Surface",
      state_text: "OSC 8 链接演示",
      fallback_text: "TUI 文本降级",
      blocks: [],
      actions: [],
      html: { storage: "inline", text: "<!doctype html><html><body>ok</body></html>" },
      data: {},
    };
    store.surfaces.set([surface]);
    store.frameTickets.set({
      surf_pty: {
        surfaceId: "surf_pty",
        url: "http://127.0.0.1:43210/api/surfaces/th_viewport/surf_pty/frame?ticket=t_pty",
        issuedAtMs: Date.now(),
        expiresAtMs: Date.now() + FRAME_TICKET_TTL_MS,
        seq: 1,
      },
    });
    store.dispatchNav({ type: "OPEN_THREAD" });
    store.requestComposerFocus();
  } else if (scenario === "conversation-local-tui") {
    store.applyFact(
      envelope(1, {
        kind: "user_input_accepted",
        content: { storage: "inline", text: "本地 TUI 发言" },
        source: "tui",
      }),
    );
    store.applyFact(
      envelope(2, {
        kind: "user_input_accepted",
        content: { storage: "inline", text: "外部来源发言" },
        source: "acp",
      }),
    );
    store.dispatchNav({ type: "OPEN_THREAD" });
  } else if (scenario !== "start") {
    seedConversation(store);
    if (scenario === "conversation-docks") {
      store.toggleDock("left");
      store.toggleDock("right");
    }
    if (scenario === "dock-split-menu") {
      store.toggleDock("left");
      store.toggleDock("right");
      store.splitDockPane("left", "files");
      store.openDockViewMenu("left", "primary");
    }
    if (scenario === "mermaid") {
      store.applyFact(
        envelope(7, {
          kind: "llm_call_committed",
          step_index: 2,
          epoch_id: "ep_viewport",
          model_id: "neutral",
          assistant_text: {
            storage: "inline",
            text: "前文\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nFAIL\n```\n\n后文",
          },
          finish_reason: { reason: "stop" },
        }),
      );
      store.streamingText.set("```mermaid\nflowchart TD\n  P --> Q");
    }
    if (scenario === "cards-overlay") {
      const surface: SurfacePayload = {
        surface_id: "surf_vis",
        kind: "schema",
        schema_version: 1,
        revision: 1,
        title: "发布检查",
        state_text: "发布检查",
        fallback_text: "发布检查降级",
        blocks: [
          { type: "markdown", text: "**发布检查**" },
          {
            type: "checklist",
            id: "todo",
            items: [{ id: "a", text: "写测试", checked: false }],
          },
          { type: "input", id: "note", label: "备注", value: "", placeholder: "补充" },
        ],
        actions: [{ id: "submit", label: "提交", prompt: "继续" }],
        data: {},
      };
      store.surfaces.set([surface]);
      store.enqueueFollowUp(FIXTURE_THREAD, "队列中的追问");
      store.applyFact(
        envelope(7, {
          kind: "decision_requested",
          decision_token: "dec_vis",
          tool_call_id: null,
          request_kind: "tool_execution",
          policy_hash: "policy_vis",
          expires_at_ms: Date.now() + 60_000,
          summary: { command: "just app-test", risk_level: "low" },
        }),
      );
      store.applyFact(
        envelope(8, {
          kind: "context_epoch_compacted",
          closed_epoch_id: "ep_vis_old",
          end_seq: 8,
          strategy: "summarize",
          tokens_before: 12000,
          tokens_after: 3400,
        }),
      );
      store.applyFact(
        envelope(9, {
          kind: "context_epoch_opened",
          epoch_id: "ep_vis",
          epoch_index: 1,
          model_id: "neutral",
          start_seq: 9,
          open_reason: "compacted",
          rollup: {
            goal: "完成视口视觉验收",
            progress: [],
            decisions: [],
            verifications: [],
            open_questions: [],
          },
        }),
      );
      const epochRow = store.transcript().find((row) => row.role === "epoch");
      if (epochRow) store.setItemExpanded(`epoch:${epochRow.id}`, true);
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "commandPalette" });
    }
    if (scenario === "conversation-reconnect") store.setConnectionState("reconnecting");
    if (scenario === "conversation-disconnect") store.setConnectionState("disconnected");
    if (scenario === "conversation-toast" || scenario === "inspect-toast") {
      store.pushToast("已复制 export 提示", "success", 0);
    }
    if (scenario === "inspect" || scenario === "inspect-toast") {
      store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" });
    }
  }

  mount(() => {
    const injected =
      scenario === "conversation-reconnect"
        ? "reconnecting"
        : scenario === "conversation-disconnect"
          ? "disconnected"
          : null;
    if (injected) {
      // ~keep 夹具维持注入的断连态，避免真实 bootstrap 成功连接后把 Banner/图标覆盖为 connected。
      effect(() => {
        if (store.connectionState() !== injected) store.setConnectionState(injected);
      });
    }
    return (
      <View testID={VIEWPORT_FIXTURE_IDS.root} class="flex-1 bg-background">
        {scenario === "icons" ? (
          <IconStrip />
        ) : scenario === "tree" ? (
          <TreeStrip />
        ) : (
          <App store={store} />
        )}
      </View>
    );
  });
}

void mountScenario();
