// ~keep
// 无头客户端核心回归：Follow-up 队列不变量、模型三态预检、Trace 选择器、决策摘要、富视图时序与只读门控。

import { expect, test } from "nsh/test";
import {
  TOOL_OUTPUT_WINDOW_MAX_BYTES,
  TOOL_OUTPUT_WINDOW_MAX_LINES,
  createAppStore,
  preflightModelSwitch,
  unwrapToolOutput,
  validateReasoningEffort,
} from "./store";
import type {
  AttachThreadResponse,
  CasRef,
  CompactEpochResponse,
  DecisionOutcome,
  FactEnvelope,
  FactPayload,
  SurfacePatchInput,
  SurfacePayload,
} from "./protocol";
import { MemoryMockTransport } from "./transport";
import {
  buildTraceTree,
  classifyInlineBanner,
  compareTraceNodes,
  filterCompletions,
  formatFooterMetrics,
  groupTranscriptItems,
  partitionDecisionSummary,
  summarizeToolCall,
} from "./selectors";
import { COMMANDS, findCommand } from "./commands";
import { runCommand } from "./components/commandRunner";
import {
  ACTION_IDS,
  ACTION_REGISTRY,
  assertValidKeybinding,
  composerAlwaysActions,
  defaultKeymapBindings,
  getAction,
  isReservedKeybinding,
  validateActionId,
  validateKeybinding,
  validateKeymapBindings,
} from "./keymap";
import { createUiExtensionRegistry } from "./registry";

class RecordingTransport extends MemoryMockTransport {
  sent: Array<{
    threadId: string;
    content: string;
    idempotencyKey: string;
    attachments?: CasRef[];
  }> = [];
  patches = 0;
  resolved: string[] = [];

  async submitInput(
    threadId: string,
    content: string,
    idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void> {
    this.sent.push({ threadId, content, idempotencyKey, attachments });
  }

  async patchSurface(
    threadId: string,
    surfaceId: string,
    expectedRevision: number,
    patch: SurfacePatchInput,
  ): Promise<SurfacePayload | null> {
    this.patches += 1;
    return super.patchSurface(threadId, surfaceId, expectedRevision, patch);
  }

  async resolveDecision(
    decisionToken: string,
    _outcome: DecisionOutcome,
    _actor: string,
  ): Promise<void> {
    this.resolved.push(decisionToken);
  }
}

class IsolatedTransport extends RecordingTransport {
  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    return { ...base, pending_decisions: [] };
  }
}

const flush = async (): Promise<void> => {
  for (let index = 0; index < 8; index += 1) {
    await Promise.resolve();
  }
};

function envelope(seq: number, payload: FactPayload, threadId = "th_trace"): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: threadId,
    thread_seq: seq,
    fact_id: `fact_${seq}`,
    fact_type: "test",
    schema_version: 1,
    correlation_id: "corr_test",
    created_at_ms: 1_700_000_000_000 + seq,
    payload,
  };
}

function emptyRollup() {
  return { goal: "trace", progress: [], decisions: [], verifications: [], open_questions: [] };
}

function sampleSurface(): SurfacePayload {
  return {
    surface_id: "surf_headless",
    kind: "schema",
    schema_version: 1,
    revision: 1,
    title: "无头视图",
    state_text: "无头状态",
    fallback_text: "无头降级",
    blocks: [],
    actions: [],
    data: {},
  };
}

const SURFACE_FACT: FactPayload = {
  kind: "extension_fact",
  namespace: "ui.surface",
  ext_type: "upsert",
  data: sampleSurface() as unknown as Record<string, unknown>,
};

test("Follow-up 队列按 threadId 隔离且自动出队只逐出目标线程", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  const itemA = store.enqueueFollowUp("th_iso_a", "A");
  const itemB = store.enqueueFollowUp("th_iso_b", "B");
  expect(itemA).toBeTruthy();
  expect(itemB).toBeTruthy();
  expect(store.followUpsFor("th_iso_a").length).toBe(1);
  expect(store.followUpsFor("th_iso_b").length).toBe(1);
  expect(itemA!.idempotency_key === itemB!.idempotency_key).toBe(false);

  expect(await store.resumeFollowUpQueue("th_iso_a")).toBe(true);
  expect(transport.sent.length).toBe(1);
  expect(transport.sent[0].threadId).toBe("th_iso_a");
  expect(transport.sent[0].content).toBe("A");
  expect(transport.sent[0].idempotencyKey).toBe(itemA!.idempotency_key);
  expect(store.followUpsFor("th_iso_a").length).toBe(0);
  expect(store.followUpsFor("th_iso_b").length).toBe(1);
  store.dispose();
});

test("Follow-up 幂等键在手动插队与自动出队间保持一致", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  const promoted = store.enqueueFollowUp("th_local_1", "first");
  expect(promoted).toBeTruthy();
  expect(await store.promoteFollowUp("th_local_1", promoted!.id)).toBe(true);
  expect(transport.sent.length).toBe(1);
  expect(transport.sent[0].idempotencyKey).toBe(promoted!.idempotency_key);
  expect(store.followUpsFor("th_local_1").length).toBe(0);

  transport.emitFact(envelope(1000, { kind: "turn_completed", total_steps: 1 }, "th_local_1"));
  await flush();
  const auto = store.enqueueFollowUp("th_local_1", "second");
  expect(auto).toBeTruthy();
  expect(await store.resumeFollowUpQueue("th_local_1")).toBe(true);
  expect(transport.sent.length).toBe(2);
  expect(transport.sent[1].idempotencyKey).toBe(auto!.idempotency_key);
  store.dispose();
});

test("Follow-up 自动出队在非 idle、待决策、只读与 CancelTurn 时暂停", async () => {
  const runningTransport = new IsolatedTransport();
  const runningStore = createAppStore(runningTransport);
  await runningStore.bootstrap();
  runningTransport.emitFact(envelope(2000, { kind: "turn_started" }, "th_local_1"));
  runningStore.enqueueFollowUp("th_local_1", "queued while running");
  expect(await runningStore.resumeFollowUpQueue("th_local_1")).toBe(false);
  expect(runningTransport.sent.length).toBe(0);
  expect(runningStore.followUpsFor("th_local_1").length).toBe(1);
  runningTransport.emitFact(envelope(2001, { kind: "turn_completed", total_steps: 1 }, "th_local_1"));
  await flush();
  expect(runningTransport.sent.length).toBe(1);
  expect(runningTransport.sent[0].content).toBe("queued while running");
  runningStore.dispose();

  const decisionTransport = new RecordingTransport();
  const decisionStore = createAppStore(decisionTransport);
  await decisionStore.bootstrap();
  decisionStore.enqueueFollowUp("th_local_1", "blocked by decision");
  expect(await decisionStore.resumeFollowUpQueue("th_local_1")).toBe(false);
  expect(decisionTransport.sent.length).toBe(0);
  expect(decisionStore.followUpsFor("th_local_1").length).toBe(1);
  decisionStore.dispose();

  const viewerTransport = new IsolatedTransport({
    actor_id: "invite:viewer",
    role: "viewer",
    scope: { kind: "all" },
    invite_id: "viewer",
  });
  const viewerStore = createAppStore(viewerTransport);
  await viewerStore.bootstrap();
  expect(viewerStore.enqueueFollowUp("th_local_1", "blocked by readonly")).toBeNull();
  expect(await viewerStore.resumeFollowUpQueue("th_local_1")).toBe(false);
  expect(viewerTransport.sent.length).toBe(0);
  expect(viewerStore.followUpsFor("th_local_1").length).toBe(0);
  viewerStore.dispose();

  const cancelTransport = new IsolatedTransport();
  const cancelStore = createAppStore(cancelTransport);
  await cancelStore.bootstrap();
  cancelStore.enqueueFollowUp("th_local_1", "queued after cancel");
  cancelStore.cancel();
  expect(cancelStore.followUpPaused()["th_local_1"]).toBe(true);
  cancelTransport.emitFact(envelope(2100, { kind: "turn_completed", total_steps: 1 }, "th_local_1"));
  await flush();
  expect(cancelTransport.sent.length).toBe(0);
  expect(cancelStore.followUpsFor("th_local_1").length).toBe(1);
  cancelStore.dispose();
});

test("Follow-up 队列支持编辑、移除与恢复", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  const first = store.enqueueFollowUp("th_local_1", "draft")!;
  const second = store.enqueueFollowUp("th_local_1", "remove me")!;
  expect(store.editFollowUp("th_local_1", first.id, "edited")).toBe(true);
  expect(store.followUpsFor("th_local_1")[0].content).toBe("edited");
  expect(store.removeFollowUp("th_local_1", second.id)).toBe(true);
  expect(store.followUpsFor("th_local_1").length).toBe(1);
  expect(store.editFollowUp("th_local_1", "missing", "x")).toBe(false);
  expect(store.removeFollowUp("th_local_1", "missing")).toBe(false);
  store.dispose();
});

test("model.switch 三态预检与 reasoning_effort 三态校验", async () => {
  expect(validateReasoningEffort(undefined, ["low", "high"]).ok).toBe(true);
  expect(validateReasoningEffort(undefined, ["low", "high"]).value).toBeUndefined();
  expect(validateReasoningEffort("", ["low", "high"]).ok).toBe(true);
  expect(validateReasoningEffort("", ["low", "high"]).value).toBe("");
  expect(validateReasoningEffort("high", ["low", "high"]).ok).toBe(true);
  expect(validateReasoningEffort("turbo", ["low", "high"]).ok).toBe(false);

  expect(
    preflightModelSwitch({
      threadStatus: "running",
      targetModel: { matches_active_tool_manifest: true },
    }),
  ).toBe("queued");
  expect(
    preflightModelSwitch({
      threadStatus: "idle",
      targetModel: { matches_active_tool_manifest: false },
    }),
  ).toBe("handoff");
  expect(
    preflightModelSwitch({
      threadStatus: "idle",
      targetModel: { matches_active_tool_manifest: true },
    }),
  ).toBe("in_place");

  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  expect(store.preflightModelSwitch("neutral")).toBe("in_place");
  expect(store.preflightModelSwitch("alt-model")).toBe("handoff");

  const changed = await store.switchModel({ model_id: "neutral", reasoning_effort: "high" });
  expect(changed).toBeTruthy();
  expect(changed!.active_reasoning_effort).toBe("high");
  expect(store.activeReasoningEffort()).toBe("high");

  const invalid = await store.switchModel({ model_id: "neutral", reasoning_effort: "turbo" });
  expect(invalid).toBeNull();

  const reset = await store.switchModel({ model_id: "neutral", reasoning_effort: "" });
  expect(reset).toBeTruthy();
  expect(store.activeReasoningEffort()).toBeNull();

  store.applyFact(envelope(2200, { kind: "turn_started" }, "th_local_1"));
  expect(store.preflightModelSwitch("neutral")).toBe("queued");
  store.dispose();
});

test("buildTraceTree 关联 Telemetry 调试事实且 compareTraceNodes 报告差异", () => {
  const requestCas: CasRef = {
    blake3: "a".repeat(64),
    byte_len: 128,
    preview: "{}",
    content_type: "application/json",
    truncated: false,
  };
  const facts: FactEnvelope[] = [
    envelope(1, {
      kind: "context_epoch_opened",
      epoch_id: "ep_a",
      epoch_index: 1,
      model_id: "neutral",
      start_seq: 1,
      rollup: emptyRollup(),
    }),
    envelope(2, { kind: "turn_started" }),
    envelope(3, { kind: "step_started", step_index: 0, epoch_id: "ep_a" }),
    envelope(4, {
      kind: "llm_call_committed",
      step_index: 0,
      epoch_id: "ep_a",
      model_id: "neutral",
      assistant_text: { storage: "inline", text: "hello" },
      usage: {
        input_tokens: 10,
        output_tokens: 5,
        cache_read_tokens: 2,
        cache_write_tokens: 0,
        cost_micros: 7,
      },
      finish_reason: "stop",
    }),
    envelope(5, {
      kind: "extension_fact",
      namespace: "debug.llm_trace",
      ext_type: "call",
      cas_refs: [requestCas],
      data: {
        epoch_id: "ep_a",
        step_index: 0,
        attempt: 1,
        model_id: "neutral",
        provider_id: "mock",
        duration_ms: 42,
        ok: true,
        error: null,
        finish_reason: "stop",
        usage: {
          input_tokens: 10,
          output_tokens: 5,
          cache_read_tokens: 2,
          cache_write_tokens: 0,
          cost_micros: 7,
        },
        prefix_digest: "digest",
        request_cas: requestCas,
        wire_request_cas: null,
      },
    }),
    envelope(6, {
      kind: "tool_call_planned",
      step_index: 0,
      tool_call_id: "tc_1",
      wire_name: "shell",
      arguments: { storage: "inline", text: "ls" },
    }),
    envelope(7, {
      kind: "tool_call_completed",
      tool_call_id: "tc_1",
      wire_name: "shell",
      is_error: false,
      output: { storage: "inline", text: "a.txt" },
      exit_code: 0,
    }),
    envelope(8, {
      kind: "decision_requested",
      decision_token: "dec_x",
      request_kind: "tool_execution",
      policy_hash: "policy",
      expires_at_ms: 999,
      summary: { command: "ls" },
    }),
    envelope(9, {
      kind: "decision_resolved",
      decision_token: "dec_x",
      outcome: { status: "approved" },
      actor: "tui",
    }),
    envelope(10, { kind: "turn_completed", total_steps: 1 }),
  ];

  const tree = buildTraceTree(facts);
  expect(tree.kind).toBe("thread");
  expect(tree.threadId).toBe("th_trace");
  expect(tree.epochs.length).toBe(1);
  expect(tree.epochs[0].epochId).toBe("ep_a");
  expect(tree.epochs[0].turns.length).toBe(1);
  expect(tree.epochs[0].turns[0].status).toBe("completed");
  const step = tree.epochs[0].turns[0].steps[0];
  expect(step.llmCalls.length).toBe(1);
  expect(step.llmCalls[0].debugTrace?.duration_ms).toBe(42);
  expect(step.llmCalls[0].casRefs?.length).toBe(1);
  expect(step.llmCalls[0].requestCasRef?.blake3).toBe("a".repeat(64));
  expect(step.toolCalls.length).toBe(1);
  expect(step.toolCalls[0].status).toBe("completed");
  expect(step.toolCalls[0].outputText).toBe("a.txt");
  expect(step.decisions.length).toBe(1);
  expect(step.decisions[0].status).toBe("resolved");

  const llm = step.llmCalls[0];
  expect(compareTraceNodes(llm, llm).equal).toBe(true);
  const otherLlm = { ...llm, modelId: "alt-model" };
  const diff = compareTraceNodes(llm, otherLlm);
  expect(diff.equal).toBe(false);
  expect(diff.differences.some((entry) => entry.path.includes("modelId"))).toBe(true);

  const toolA = step.toolCalls[0];
  const toolB = { ...toolA, outputText: "b.txt" };
  const toolDiff = compareTraceNodes(toolA, toolB);
  expect(toolDiff.equal).toBe(false);
  expect(toolDiff.differences.some((entry) => entry.path === "outputText")).toBe(true);
});

test("partitionDecisionSummary 高亮通用键并不硬编码 tool/detail", () => {
  const partition = partitionDecisionSummary({
    command: "rm -rf build",
    path: "/repo/build",
    reason: "clean",
    risk_level: "high",
    scope: "project",
    tool: "shell",
    detail: "remove build",
    timeout: 30,
  });
  expect(partition.highlights.map((entry) => entry.key)).toEqual([
    "command",
    "path",
    "reason",
    "risk_level",
    "scope",
  ]);
  expect(partition.highlights[0].value).toBe("rm -rf build");
  expect(partition.remaining.map((entry) => entry.key)).toEqual(["tool", "detail", "timeout"]);
  expect(partition.highlights.some((entry) => entry.key === "tool")).toBe(false);

  const toolOnly = partitionDecisionSummary({ tool: "shell", detail: "ls" });
  expect(toolOnly.highlights.length).toBe(0);
  expect(toolOnly.remaining.length).toBe(2);
});

test("filterCompletions 按 kind 与 query 过滤命令、文件与技能", () => {
  const commands = filterCompletions("command", "/in", COMMANDS);
  expect(commands.some((command) => command.name === "/inspect")).toBe(true);
  const files = filterCompletions("file", "@store", [
    { path: "app/src/store.ts" },
    { path: "app/src/transport.ts" },
  ]);
  expect(files.length).toBe(1);
  expect(files[0].path).toBe("app/src/store.ts");
  const skills = filterCompletions("skill", "$dev", [
    { name: "xylitol-dev", description: "dev" },
    { name: "other", description: "other" },
  ]);
  expect(skills.length).toBe(1);
  expect(skills[0].name).toBe("xylitol-dev");
});

test("命令目录包含 V1.0 命令且 /clear 不是别名", () => {
  const names = COMMANDS.map((command) => command.name);
  expect(names).toEqual([
    "/new",
    "/threads",
    "/fork",
    "/model",
    "/compact",
    "/mcp",
    "/inspect",
    "/theme",
    "/dock",
    "/split",
    "/merge",
    "/help",
  ]);
  expect(findCommand("/debug")?.name).toBe("/inspect");
  expect(findCommand("/clear")).toBeNull();
  expect(findCommand("/inspect compare")?.id).toBe("inspect");
  expect(findCommand("/split")?.id).toBe("split");
  expect(findCommand("/merge")?.id).toBe("merge");
});

test("keymap 仅拒绝终端保留键 Ctrl+M 并校验动作 ID 前缀", () => {
  expect(validateKeybinding("Ctrl+M").valid).toBe(false);
  expect(validateKeybinding("ctrl+g").valid).toBe(true);
  expect(validateKeybinding("CTRL+M").valid).toBe(false);
  expect(isReservedKeybinding("Control+M")).toBe(true);
  expect(validateKeybinding("ctrl+shift+m").valid).toBe(true);
  expect(validateKeybinding("mod+k").valid).toBe(true);
  expect(assertValidKeybinding("Ctrl+G")).toBe("ctrl+g");
  expect(validateActionId(ACTION_IDS.commandInspect)).toBe(true);
  expect(validateActionId("command.inspect")).toBe(false);
  expect(validateActionId("xylitol::does.not.exist")).toBe(false);
  for (const action of ACTION_REGISTRY) {
    expect(action.id.startsWith("xylitol::")).toBe(true);
  }
  expect(validateKeymapBindings(defaultKeymapBindings()).valid).toBe(true);
  expect(getAction(ACTION_IDS.composerEditorModal)?.defaultBinding).toBe("ctrl+g");
  expect(
    defaultKeymapBindings()
      .filter((binding) => binding.actionId === ACTION_IDS.dockToggleLeft)
      .map((binding) => binding.binding),
  ).toEqual(["ctrl+b"]);
  expect(
    defaultKeymapBindings()
      .filter((binding) => binding.actionId === ACTION_IDS.dockToggleRight)
      .map((binding) => binding.binding),
  ).toEqual(["ctrl+\\", "ctrl+4"]);
  const invalid = validateKeymapBindings([
    { actionId: ACTION_IDS.commandPalette, binding: "mod+k" },
    { actionId: ACTION_IDS.commandNew, binding: "Ctrl+M" },
  ]);
  expect(invalid.valid).toBe(false);
  expect(invalid.errors.length).toBe(1);
});

test("openRichView 仅在 api.open 成功后登记 richOpen", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  transport.emitFact(envelope(3000, SURFACE_FACT, "th_local_1"));
  const surface = store.surfaces()[0];

  const globals = globalThis as unknown as { parent?: unknown };
  const originalParent = globals.parent;
  const opened: string[] = [];
  const closed: string[] = [];
  const updated: string[] = [];
  let shouldThrow = true;
  globals.parent = {
    __xylitolOverlay: {
      open: (options: { surfaceId: string }) => {
        if (shouldThrow) throw new Error("overlay failed");
        opened.push(options.surfaceId);
      },
      update: (options: { surfaceId: string }) => {
        updated.push(options.surfaceId);
      },
      close: (surfaceId: string) => {
        closed.push(surfaceId);
      },
    },
  };
  try {
    await store.openRichView(surface);
    expect(opened.length).toBe(0);
    expect(
      store.transcript().some((item) => item.isError && item.text.includes("打开富视图失败")),
    ).toBe(true);
    store.dispose();
    expect(closed.includes(surface.surface_id)).toBe(false);
    expect(updated.includes(surface.surface_id)).toBe(false);

    shouldThrow = false;
    await store.openRichView(surface);
    expect(opened.length).toBe(1);
    store.dispose();
    expect(closed.includes(surface.surface_id)).toBe(true);
  } finally {
    globals.parent = originalParent;
  }
});

test("Viewer 主体只读门控：写动作全部被拦截", async () => {
  const transport = new RecordingTransport({
    actor_id: "invite:readonly",
    role: "viewer",
    scope: { kind: "all" },
    invite_id: "readonly",
  });
  const store = createAppStore(transport);
  await store.bootstrap();
  expect(store.isReadOnly()).toBe(true);

  store.submit("blocked");
  store.resolveDecision("dec_tok_1", true);
  expect(await store.switchModel({ model_id: "neutral", reasoning_effort: "high" })).toBeNull();
  expect(await store.compactEpoch()).toBeNull();
  expect(await store.newThread()).toBeNull();

  transport.emitFact(envelope(3100, SURFACE_FACT, "th_local_1"));
  const surface = store.surfaces()[0];
  expect(await store.patchSurface(surface.surface_id, { type: "raw", state_text: "x" })).toBeNull();
  store.triggerSurfaceAction(surface, { id: "submit", label: "提交" });

  expect(store.enqueueFollowUp("th_local_1", "queued")).toBeNull();
  expect(await store.promoteFollowUp("th_local_1", "missing")).toBe(false);
  expect(await store.resumeFollowUpQueue("th_local_1")).toBe(false);

  expect(transport.sent.length).toBe(0);
  expect(transport.patches).toBe(0);
  expect(transport.resolved.length).toBe(0);
  expect(store.followUpsFor("th_local_1").length).toBe(0);
  expect(store.pendingDecisions().length).toBe(1);
  store.dispose();
});

test("工具生命周期按 tool_call_id 合并并跟踪展开与 CAS 分页", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  transport.emitFact(
    envelope(
      4000,
      {
        kind: "tool_call_planned",
        step_index: 0,
        tool_call_id: "tc_merge",
        wire_name: "shell",
        arguments: { storage: "inline", text: "ls" },
      },
      "th_local_1",
    ),
  );
  expect(store.transcript().filter((item) => item.toolCallId === "tc_merge").length).toBe(1);

  transport.emitFact(
    envelope(
      4001,
      {
        kind: "tool_call_completed",
        tool_call_id: "tc_merge",
        wire_name: "shell",
        is_error: false,
        output: { storage: "inline", text: "done" },
        exit_code: 0,
      },
      "th_local_1",
    ),
  );
  const merged = store.transcript().filter((item) => item.toolCallId === "tc_merge");
  expect(merged.length).toBe(1);
  expect(merged[0].status).toBe("completed");
  expect(merged[0].outputText).toBe("done");
  expect(merged[0].text).toBe("done");

  expect(store.toggleToolExpanded("tc_merge")).toBe(true);
  expect(store.transcript().find((item) => item.toolCallId === "tc_merge")!.expanded).toBe(true);
  expect(store.setToolExpanded("tc_merge", false)).toBe(true);
  expect(store.transcript().find((item) => item.toolCallId === "tc_merge")!.expanded).toBe(false);

  const put = await transport.putCasBlob({
    data_base64: "aGVsbG8gd29ybGQ=",
    content_type: "text/plain",
  });
  transport.emitFact(
    envelope(
      4002,
      {
        kind: "tool_call_completed",
        tool_call_id: "tc_cas",
        wire_name: "shell",
        is_error: false,
        output: {
          storage: "cas",
          blake3: put.cas_ref.blake3,
          byte_len: put.cas_ref.byte_len,
          preview: "hello ",
          content_type: "text/plain",
          truncated: true,
        },
      },
      "th_local_1",
    ),
  );
  const casBefore = store.transcript().find((item) => item.toolCallId === "tc_cas")!;
  expect(casBefore.loadedTail).toBe(false);
  expect(casBefore.offset).toBe(6);

  const chunk = await store.readCasMore("tc_cas", 5);
  expect(chunk?.content).toBe("world");
  const casChunked = store.transcript().find((item) => item.toolCallId === "tc_cas")!;
  expect(casChunked.outputText).toBe("hello world");
  expect(casChunked.offset).toBe(11);

  const tail = await store.readCasTail("tc_cas", 5);
  expect(tail?.content).toBe("world");
  const casTail = store.transcript().find((item) => item.toolCallId === "tc_cas")!;
  expect(casTail.loadedTail).toBe(true);
  expect(casTail.outputText).toBe("…(已跳过前 6 字节)…\nworld");
  store.dispose();
});

test("rawFacts、switchThread、内联 epoch 与 Toast/Theme 归约", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  transport.emitFact(
    envelope(
      6001,
      {
        kind: "user_input_accepted",
        content: { storage: "inline", text: "hi" },
        source: "plugin:auto",
        attachments: [
          {
            blake3: "b".repeat(64),
            byte_len: 16,
            preview: "",
            content_type: "image/png",
            truncated: false,
          },
        ],
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      6002,
      {
        kind: "context_epoch_compacted",
        closed_epoch_id: "ep_1",
        end_seq: 10,
        strategy: "rollup",
        tokens_before: 12_000,
        tokens_after: 3_000,
      },
      "th_local_1",
    ),
  );
  expect(store.rawFacts().length).toBe(2);
  expect(buildTraceTree(store.rawFacts()).threadId).toBe("th_local_1");
  const userRow = store.transcript().find((item) => item.role === "user")!;
  expect(userRow.source).toBe("plugin:auto");
  expect(userRow.attachments?.length).toBe(1);
  expect(store.transcript().some((item) => item.role === "epoch" && item.epochId === "ep_1")).toBe(
    true,
  );

  const switched = await store.switchThread("th_target_2");
  expect(switched?.thread.thread_id).toBe("th_target_2");
  expect(store.thread().thread_id).toBe("th_target_2");
  expect(store.rawFacts().length).toBe(0);

  const toastId = store.pushToast("已复制", "success");
  expect(store.toasts().length).toBe(1);
  store.dismissToast(toastId);
  expect(store.toasts().length).toBe(0);
  store.setThemeMode("dark");
  expect(store.themeMode()).toBe("dark");
  store.dispose();
});

test("keymap 区分 composer_always 通道且不与换行键冲突", () => {
  expect(getAction(ACTION_IDS.composerFollowUp)?.defaultBinding).toBe("alt+enter");
  expect(getAction(ACTION_IDS.composerFollowUp)?.secondaryBindings).toEqual(["ctrl+enter"]);
  expect(getAction(ACTION_IDS.composerNewline)?.defaultBinding).toBe("shift+enter");
  expect(getAction(ACTION_IDS.composerNewlineFallback)?.defaultBinding).toBe("ctrl+j");
  expect(getAction(ACTION_IDS.followUpPromote)?.defaultBinding).not.toBe("shift+enter");
  const alwaysIds = composerAlwaysActions().map((action) => action.id);
  expect(alwaysIds.includes(ACTION_IDS.composerFollowUp)).toBe(true);
  expect(alwaysIds.includes(ACTION_IDS.composerNewlineFallback)).toBe(true);
  expect(alwaysIds.includes(ACTION_IDS.commandPalette)).toBe(false);
});

test("reasoning_delta 与 task_heartbeat 被消费且未知 ExtensionFact 静默忽略", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  const before = store.transcript().length;

  transport.emitFact(
    envelope(
      5000,
      {
        kind: "extension_fact",
        namespace: "vendor.unknown",
        ext_type: "unknown",
        data: { opaque: true },
      },
      "th_local_1",
    ),
  );
  expect(store.transcript().length).toBe(before);
  expect(store.surfaces().length).toBe(0);

  transport.emitDelta({
    kind: "reasoning_delta",
    thread_id: "th_local_1",
    correlation_id: "corr_trace",
    step_index: 0,
    delta: "思考",
  });
  transport.emitDelta({
    kind: "task_heartbeat",
    thread_id: "th_local_1",
    correlation_id: "corr_trace",
    phase: "tool",
    elapsed_ms: 25,
    rss_bytes: 1024,
  });
  expect(store.reasoningText()).toBe("思考");
  expect(store.taskHeartbeat()?.phase).toBe("tool");
  expect(store.taskHeartbeat()?.elapsed_ms).toBe(25);

  store.setInspectTab("compare");
  expect(store.inspectTab()).toBe("compare");
  store.toggleDock("left");
  expect(store.docks().left.open).toBe(true);
  expect(store.docks().left.openIntent).toBe(true);
  store.switchDockView("left", "mcp");
  expect(store.docks().left.group.primary?.id).toBe("mcp");
  store.moveDockView("left");
  expect(store.docks().right.group.views[0]?.id).toBe("mcp");
  expect(store.docks().right.group.primary?.id).toBe("mcp");
  expect(store.docks().right.open).toBe(true);
  expect(store.docks().left.open).toBe(true);
  expect(store.docks().left.group.primary?.id).toBe("btw");
  store.splitDockPane("left", "files");
  expect(store.docks().left.group.split?.id).toBe("files");
  // ~keep 分屏中移走上方视图：下方视图自动合并升为单栏主视图。
  store.moveDockView("left");
  expect(store.docks().left.group.primary?.id).toBe("files");
  expect(store.docks().left.group.split).toBeNull();
  expect(store.docks().right.group.primary?.id).toBe("btw");
  store.closeDock("right");
  expect(store.docks().right.open).toBe(false);
  expect(store.docks().right.openIntent).toBe(false);
  expect(store.docks().right.group.views.length).toBeGreaterThan(0);
  store.dispose();
});

test("UI 扩展注册表只读且可按 slot 查询 Dock 挂件与 toolRenderer", () => {
  const registry = createUiExtensionRegistry([
    {
      id: "ext.alpha",
      name: "Alpha",
      version: "1.0.0",
      surfaceRenderers: [{ id: "renderer.html", surfaceKind: "html", title: "HTML" }],
      toolRenderers: [{ id: "tool.web_search", wireName: "web_search", title: "Search" }],
      commands: [{ id: "ext.alpha.cmd", name: "/alpha" }],
      dockWidgets: [
        { id: "widget.inspect", title: "Inspect", slot: "right" },
        { id: "widget.threads", title: "Threads", slot: "both" },
      ],
    },
  ]);
  expect(registry.surfaceRenderer("html")?.id).toBe("renderer.html");
  expect(registry.surfaceRenderer("missing")).toBeNull();
  expect(registry.toolRenderer("web_search")?.id).toBe("tool.web_search");
  expect(registry.toolRenderer("missing")).toBeNull();
  expect(registry.commands().length).toBe(1);
  expect(registry.dockWidgets("left").map((widget) => widget.id)).toEqual(["widget.threads"]);
  expect(registry.dockWidgets("right").length).toBe(2);
  expect(registry.extension("ext.alpha")?.version).toBe("1.0.0");
  expect(Object.isFrozen(registry)).toBe(true);
});

test("新增 Fact（FinishReason/ProjectRewound/Handoff/SkillTrigger/CodeMode Audit/Aborted）归约", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  transport.emitFact(
    envelope(
      7001,
      {
        kind: "llm_call_committed",
        model_id: "claude-sonnet-4",
        assistant_text: { storage: "inline", text: "部分输出" },
        finish_reason: { reason: "length" },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7002,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_rc",
        wire_name: "run_code",
        side_effect: "read_only",
        arguments: { storage: "inline", text: "{\"code\":\"return 1\"}" },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7003,
      {
        kind: "tool_call_completed",
        tool_call_id: "tc_rc",
        wire_name: "run_code",
        is_error: false,
        duration_ms: 145,
        output: { storage: "inline", text: "{\"result\":1}" },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7004,
      {
        kind: "extension_fact",
        namespace: "codemode",
        ext_type: "execution_audit",
        data: {
          entries: [
            { call_index: 0, wire_name: "grep", ok: true, duration_ms: 24 },
            { call_index: 1, wire_name: "read", ok: true, duration_ms: 11 },
          ],
        },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7005,
      {
        kind: "tool_call_aborted",
        tool_call_id: "tc_abort",
        wire_name: "bash",
        reason: "timeout",
        duration_ms: 30_000,
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7006,
      {
        kind: "checkpoint_recorded",
        checkpoint_id: "cp_4",
        anchor: { backend: "git_shadow", object_ref: "abc123" },
        reason: "turn_end",
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7007,
      {
        kind: "project_rewound",
        from_checkpoint_id: "cp_5",
        to_checkpoint_id: "cp_4",
        scope: { mode: "full_project" },
        invalidated_verification_ids: ["v1"],
        diff_summary: { files_changed: 2 },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7008,
      {
        kind: "context_epoch_opened",
        epoch_id: "ep_handoff",
        epoch_index: 2,
        model_id: "gpt-5",
        start_seq: 7008,
        open_reason: "tool_manifest_changed",
        rollup: { goal: "继续重构", progress: [], decisions: [], verifications: [], open_questions: [] },
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      7009,
      {
        kind: "extension_fact",
        namespace: "context.delta",
        ext_type: "skill_trigger",
        data: { skill_name: "xylitol-dev", description: "门禁规范" },
      },
      "th_local_1",
    ),
  );

  const rows = store.transcript();
  expect(rows.find((row) => row.role === "assistant")?.finishReason).toEqual({ reason: "length" });
  const rc = rows.find((row) => row.toolCallId === "tc_rc")!;
  expect(rc.sideEffect).toBe("read_only");
  expect(rc.durationMs).toBe(145);
  expect(rc.nestedCalls?.length).toBe(2);
  const aborted = rows.find((row) => row.toolCallId === "tc_abort")!;
  expect(aborted.abortReason).toBe("timeout");
  expect(aborted.expanded).toBe(true);
  expect(rows.some((row) => row.systemKind === "rewind" && row.invalidatedVerificationCount === 1)).toBe(true);
  expect(rows.some((row) => row.role === "epoch" && row.epochKind === "handoff")).toBe(true);
  expect(rows.some((row) => row.systemKind === "skill" && row.skillName === "xylitol-dev")).toBe(true);
  expect(rows.some((row) => row.text.includes("cp_4") && row.systemKind !== "rewind")).toBe(false);
  store.dispose();
});

test("流内补全归约：时间戳、Steer、历史思考、轮次收束、活动组、参数摘要与 Footer/Banner", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  transport.emitFact(envelope(8001, { kind: "turn_started" }, "th_local_1"));
  transport.emitFact(
    envelope(
      8002,
      {
        kind: "user_input_accepted",
        content: { storage: "inline", text: "插队先跑 cli 测试" },
        source: "ui",
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "reasoning_delta",
    thread_id: "th_local_1",
    correlation_id: "c1",
    step_index: 0,
    delta: "分析 bridge 宽度约束",
  });
  transport.emitFact(
    envelope(
      8003,
      {
        kind: "llm_call_committed",
        step_index: 0,
        epoch_id: "ep_1",
        model_id: "claude-sonnet-4",
        assistant_text: { storage: "inline", text: "结论如下" },
        finish_reason: { reason: "stop" },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_bash",
    stream: "stdout",
    chunk: "ok\n",
  });
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_bash",
    stream: "stderr",
    chunk: "warn\n",
  });
  transport.emitFact(
    envelope(8004, { kind: "turn_completed", total_steps: 2 }, "th_local_1"),
  );
  transport.emitFact(
    envelope(
      8005,
      {
        kind: "context_epoch_compacted",
        closed_epoch_id: "ep_1",
        end_seq: 8004,
        strategy: "manual",
        tokens_before: 84_000,
        tokens_after: 18_000,
      },
      "th_local_1",
    ),
  );
  transport.emitFact(
    envelope(
      8006,
      {
        kind: "context_epoch_opened",
        epoch_id: "ep_2",
        epoch_index: 2,
        model_id: "claude-sonnet-4",
        start_seq: 8006,
        open_reason: "compacted",
        rollup: {
          goal: "完成流式展示层",
          progress: [],
          decisions: [],
          verifications: [],
          open_questions: [],
        },
      },
      "th_local_1",
    ),
  );

  const rows = store.transcript();
  const steerRow = rows.find((r) => r.role === "user")!;
  expect(steerRow.isSteer).toBe(true);
  expect(typeof steerRow.createdAtMs).toBe("number");

  const assistantRow = rows.find((r) => r.role === "assistant")!;
  expect(assistantRow.modelId).toBe("claude-sonnet-4");
  expect(assistantRow.reasoningText).toBe("分析 bridge 宽度约束");

  const bashRow = rows.find((r) => r.toolCallId === "tc_bash")!;
  expect(bashRow.outputChunks?.length).toBe(2);
  expect(bashRow.outputChunks?.[1]).toEqual({ stream: "stderr", text: "warn\n" });

  const summaryRow = rows.find((r) => r.systemKind === "turn_summary")!;
  expect(summaryRow.turnSummary?.steps).toBe(2);
  expect(summaryRow.text).toContain("已完成 · 2 步");

  const epochRow = rows.find((r) => r.role === "epoch" && r.epochKind === "compacted")!;
  expect(epochRow.rollup?.goal).toBe("完成流式展示层");

  expect(store.toggleItemExpanded("paste:1")).toBe(true);
  expect(store.isItemExpanded("paste:1")).toBe(true);

  const grouped = groupTranscriptItems([
    { id: "t1", role: "tool", wireName: "read", sideEffect: "read_only", durationMs: 10 },
    { id: "t2", role: "tool", wireName: "glob", sideEffect: "read_only", durationMs: 8 },
    { id: "t3", role: "tool", wireName: "edit", sideEffect: "project_write", durationMs: 9 },
  ]);
  expect(grouped.length).toBe(2);
  expect(grouped[0].kind).toBe("activity_group");
  if (grouped[0].kind === "activity_group") {
    expect(grouped[0].summaryLabel).toContain("探索了 2 项");
    expect(grouped[0].totalDurationMs).toBe(18);
  }

  const editSummary = summarizeToolCall({
    wireName: "edit",
    argumentsText: JSON.stringify({
      path: "crates/xylitol-cli/src/bridge.rs",
      old_string: "a\nb",
      new_string: "a\nb\nc",
    }),
  });
  expect(editSummary.target).toBe("crates/xylitol-cli/src/bridge.rs");
  expect(editSummary.meta).toBe("+3 -2");

  const footer = formatFooterMetrics({
    threadStatus: "idle",
    activeModelId: "claude-sonnet-4",
    activeReasoningEffort: "high",
    models: {
      default_model_id: "claude-sonnet-4",
      profiles: [],
      models: [
        {
          model_id: "claude-sonnet-4",
          profile_name: "default",
          context_window: 200_000,
          reasoning_levels: ["low", "medium", "high"],
          available: true,
          modalities: { image: true, pdf: true, audio: false, video: false },
        },
      ],
    },
    meter: {
      total_input_tokens: 100_000,
      total_output_tokens: 4_000,
      total_cached_tokens: 82_000,
      total_cost_micros: 140_000,
      active_context_tokens_est: 76_000,
      elapsed_ms: 4_200,
    },
    pendingDecisionCount: 0,
    connectionState: "connected",
  });
  expect(footer.contextPercent).toBe(38);
  expect(footer.cachePercent).toBe(82);
  expect(footer.costText).toBe("$0.14");

  const banner = classifyInlineBanner({
    threadStatus: "idle",
    connectionState: "connected",
    missingApiKey: true,
  });
  expect(banner?.kind).toBe("missing_api_key");

  store.dispatchNav({ type: "OPEN_INSPECT", tab: "payloadViewer" });
  expect(store.nav().screen).toBe("S3_Inspect");
  expect(store.nav().context.topTabsVisible).toBe(true);
  expect(store.inspectTab()).toBe("payloadViewer");
  store.dispatchNav({ type: "ESC" });
  expect(store.nav().screen).toBe("S1_Start");
  expect(store.nav().context.topTabsVisible).toBe(false);
  store.dispose();
});

test("主动提交的新消息不因乐观 running 误标为插队，运行中提交仍标记插队", async () => {
  const transport = new MemoryMockTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  store.submit("首条正常消息");
  await flush();
  const first = store.transcript().filter((row) => row.role === "user").at(-1);
  expect(first?.isSteer).toBe(false);

  transport.emitFact(envelope(9001, { kind: "turn_started" }, "th_local_1"));
  store.submit("运行中插队");
  await flush();
  const steered = store.transcript().filter((row) => row.role === "user").at(-1);
  expect(steered?.isSteer).toBe(true);
  store.dispose();
});

test("Esc/取消立即阻断在途 chunk 且二次取消幂等重发 cancelTurn", async () => {
  class PendingCancelTransport extends IsolatedTransport {
    cancelCalls: string[] = [];
    async cancelTurn(threadId: string): Promise<void> {
      this.cancelCalls.push(threadId);
    }
  }
  const transport = new PendingCancelTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  transport.emitFact(envelope(12001, { kind: "turn_started" }, "th_local_1"));
  transport.emitFact(
    envelope(
      12002,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_escape",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "echo hi" }) },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_escape",
    stream: "stdout",
    chunk: "first\n",
  });
  transport.emitDelta({
    kind: "reasoning_delta",
    thread_id: "th_local_1",
    correlation_id: "c_escape",
    step_index: 0,
    delta: "thinking",
  });
  expect(store.reasoningText()).toBe("thinking");

  store.cancel();
  expect(store.nav().context.isRunning).toBe(true);
  expect(store.nav().context.cancelling).toBe(true);
  expect(transport.cancelCalls.length).toBe(1);
  expect(store.streamingText()).toBe("");
  expect(store.reasoningText()).toBe("");
  const before = store.transcript().find((row) => row.toolCallId === "tc_escape")!;

  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_escape",
    stream: "stdout",
    chunk: "late-chunk\n",
  });
  transport.emitDelta({
    kind: "assistant_text_delta",
    thread_id: "th_local_1",
    correlation_id: "c_escape",
    step_index: 0,
    delta: "late-text",
  });
  transport.emitDelta({
    kind: "reasoning_delta",
    thread_id: "th_local_1",
    correlation_id: "c_escape",
    step_index: 0,
    delta: "late-reasoning",
  });
  const after = store.transcript().find((row) => row.toolCallId === "tc_escape")!;
  expect(after.outputText).toBe(before.outputText);
  expect(after.outputChunks?.length).toBe(before.outputChunks?.length);
  expect(store.streamingText()).toBe("");
  expect(store.reasoningText()).toBe("");

  store.cancel();
  expect(transport.cancelCalls.length).toBe(2);
  transport.emitFact(
    envelope(12003, { kind: "turn_cancelled", reason: "user_cancelled" }, "th_local_1"),
  );
  expect(store.thread().status).toBe("idle");
  expect(store.nav().context.isRunning).toBe(false);
  expect(store.nav().context.cancelling).toBe(false);

  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_escape",
    stream: "stdout",
    chunk: "post-cancel\n",
  });
  expect(store.transcript().find((row) => row.toolCallId === "tc_escape")!.outputText).toBe(
    before.outputText,
  );
  transport.emitFact(
    envelope(
      12004,
      { kind: "tool_call_aborted", tool_call_id: "tc_escape", wire_name: "bash", reason: "user_cancelled" },
      "th_local_1",
    ),
  );
  expect(store.transcript().find((row) => row.toolCallId === "tc_escape")!.status).toBe(
    "aborted",
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_escape",
    stream: "stdout",
    chunk: "still-dropped\n",
  });
  expect(store.transcript().find((row) => row.toolCallId === "tc_escape")!.status).toBe(
    "aborted",
  );

  transport.emitFact(envelope(12005, { kind: "turn_started" }, "th_local_1"));
  transport.emitFact(
    envelope(
      12006,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_next",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "echo next" }) },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_next",
    stream: "stdout",
    chunk: "fresh\n",
  });
  expect(store.transcript().find((row) => row.toolCallId === "tc_next")?.outputText).toContain(
    "fresh",
  );
  store.dispose();
});

test("取消在途切至空闲线程清理取消水位并可正常退出 Inspect 与恢复新流", async () => {
  class PendingCancelTransport extends IsolatedTransport {
    async cancelTurn(_threadId: string): Promise<void> {
      await new Promise<void>(() => undefined);
    }
  }
  const transport = new PendingCancelTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  transport.emitFact(envelope(13001, { kind: "turn_started" }, "th_local_1"));
  transport.emitFact(
    envelope(
      13002,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_cancel_switch",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "sleep 30" }) },
      },
      "th_local_1",
    ),
  );
  store.cancel();
  expect(store.nav().context.isRunning).toBe(true);
  expect(store.nav().context.cancelling).toBe(true);

  await store.switchThread("th_idle_b");
  expect(store.thread().thread_id).toBe("th_idle_b");
  expect(store.thread().status).toBe("idle");
  expect(store.nav().context.isRunning).toBe(false);
  expect(store.nav().context.cancelling).toBe(false);

  store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" });
  expect(store.nav().screen).toBe("S3_Inspect");
  store.dispatchNav({ type: "ESC" });
  expect(store.nav().screen).toBe("S1_Start");

  await store.switchThread("th_local_1");
  transport.emitFact(
    envelope(
      13003,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_after_switch",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "echo ok" }) },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_after_switch",
    stream: "stdout",
    chunk: "restored\n",
  });
  expect(
    store.transcript().find((row) => row.toolCallId === "tc_after_switch")?.outputText,
  ).toContain("restored");
  transport.emitDelta({
    kind: "assistant_text_delta",
    thread_id: "th_local_1",
    correlation_id: "c_after_switch",
    step_index: 0,
    delta: "fresh-after-return",
  });
  expect(store.streamingText()).toContain("fresh-after-return");
  store.dispose();
});

test("tool_output_chunk 去重校验 stream，stderr offset_bytes=0 首块不被 stdout 吞掉", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  transport.emitFact(
    envelope(
      14001,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_streams",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "echo out; echo err >&2" }) },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_streams",
    stream: "stdout",
    offset_bytes: 0,
    chunk: "out\n",
  });
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_streams",
    stream: "stderr",
    offset_bytes: 0,
    chunk: "err\n",
  });
  const item = store.transcript().find((row) => row.toolCallId === "tc_streams")!;
  expect(item.outputChunks?.map((chunk) => `${chunk.stream}:${chunk.text}`)).toEqual([
    "stdout:out\n",
    "stderr:err\n",
  ]);
  expect(item.outputText).toBe("out\nerr\n");
  store.dispose();
});

test("工具输出 10 万行滚动窗口、内联 bash CAS 解包与完成/中止清空 chunks", async () => {
  const transport = new IsolatedTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  transport.emitFact(
    envelope(
      13001,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_huge",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "seq 1 101000" }) },
      },
      "th_local_1",
    ),
  );
  for (let batch = 0; batch < 1000; batch += 1) {
    let chunk = "";
    for (let line = 0; line < 101; line += 1) {
      chunk += `line-${batch * 101 + line}\n`;
    }
    transport.emitDelta({
      kind: "tool_output_chunk",
      thread_id: "th_local_1",
      tool_call_id: "tc_huge",
      stream: "stdout",
      chunk,
    });
  }
  const huge = store.transcript().find((row) => row.toolCallId === "tc_huge")!;
  expect(huge.outputText).toContain("line-100999");
  expect(huge.outputText!.length <= TOOL_OUTPUT_WINDOW_MAX_BYTES).toBe(true);
  expect(huge.outputText!.split("\n").length <= TOOL_OUTPUT_WINDOW_MAX_LINES).toBe(true);
  const joinedChunks = (huge.outputChunks ?? []).map((chunk) => chunk.text).join("");
  expect(joinedChunks).toContain("line-100999");
  expect(joinedChunks.length <= TOOL_OUTPUT_WINDOW_MAX_BYTES).toBe(true);
  expect(joinedChunks.split("\n").length <= TOOL_OUTPUT_WINDOW_MAX_LINES).toBe(true);

  transport.emitFact(
    envelope(
      13002,
      {
        kind: "tool_call_completed",
        tool_call_id: "tc_huge",
        wire_name: "bash",
        is_error: false,
        output: { storage: "inline", text: "done" },
        exit_code: 0,
      },
      "th_local_1",
    ),
  );
  expect(store.transcript().find((row) => row.toolCallId === "tc_huge")!.outputChunks).toEqual(
    [],
  );

  transport.emitFact(
    envelope(
      13003,
      {
        kind: "tool_call_planned",
        tool_call_id: "tc_abort_clear",
        wire_name: "bash",
        arguments: { storage: "inline", text: JSON.stringify({ command: "sleep 10" }) },
      },
      "th_local_1",
    ),
  );
  transport.emitDelta({
    kind: "tool_output_chunk",
    thread_id: "th_local_1",
    tool_call_id: "tc_abort_clear",
    stream: "stdout",
    chunk: "partial\n",
  });
  transport.emitFact(
    envelope(
      13004,
      {
        kind: "tool_call_aborted",
        tool_call_id: "tc_abort_clear",
        wire_name: "bash",
        reason: "timeout",
        partial_output: { storage: "inline", text: "partial\n" },
      },
      "th_local_1",
    ),
  );
  expect(
    store.transcript().find((row) => row.toolCallId === "tc_abort_clear")!.outputChunks,
  ).toEqual([]);

  const cas = {
    blake3: "e".repeat(64),
    byte_len: 120_000,
    preview: "preview\n",
    content_type: "text/plain",
    truncated: true,
  };
  const envelopeText = JSON.stringify({
    exit_code: 0,
    output: "preview\n",
    cas_ref: cas,
    truncated: true,
    duration_ms: 5,
  });
  transport.emitFact(
    envelope(
      13005,
      {
        kind: "tool_call_completed",
        tool_call_id: "tc_inline_cas",
        wire_name: "bash",
        is_error: false,
        output: { storage: "inline", text: envelopeText },
        exit_code: 0,
      },
      "th_local_1",
    ),
  );
  const inlineItem = store.transcript().find((row) => row.toolCallId === "tc_inline_cas")!;
  expect(inlineItem.outputText).toBe("preview\n");
  expect(inlineItem.casRef?.blake3).toBe(cas.blake3);
  expect(inlineItem.casRef?.byte_len).toBe(cas.byte_len);
  const unwrapped = unwrapToolOutput(envelopeText);
  expect(unwrapped.casRef?.blake3).toBe(cas.blake3);
  expect(unwrapped.exitCode).toBe(0);
  store.dispose();
});

test("熔断态 /compact 提示与失败 toast、显式提交与 context_epoch 复位", async () => {
  class RejectCompactTransport extends IsolatedTransport {
    async compactEpoch(): Promise<CompactEpochResponse> {
      throw new Error("mock compact failure");
    }
  }
  const failTransport = new RejectCompactTransport();
  const failStore = createAppStore(failTransport);
  await failStore.bootstrap();
  runCommand(failStore, findCommand("/compact")!);
  expect(failStore.toasts().some((toast) => toast.message.includes("正在压缩上下文"))).toBe(true);
  await flush();
  expect(
    failStore
      .toasts()
      .some((toast) => toast.variant === "error" && toast.message.includes("上下文压缩失败")),
  ).toBe(true);
  failStore.dispose();

  const meter = {
    total_input_tokens: 100,
    total_output_tokens: 20,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    active_context_tokens_est: 120,
    elapsed_ms: 10,
  };

  const submitTransport = new IsolatedTransport();
  const submitStore = createAppStore(submitTransport);
  await submitStore.bootstrap();
  submitTransport.emitFact(
    envelope(
      14001,
      { kind: "budget_exhausted", meter, reason: { kind: "max_retries_exceeded" } },
      "th_local_1",
    ),
  );
  expect(submitStore.thread().status).toBe("budget_exhausted");
  expect(await submitStore.submit("显式恢复提交")).toBe(true);
  expect(submitTransport.sent.some((item) => item.content === "显式恢复提交")).toBe(true);
  submitStore.dispose();

  const compactTransport = new IsolatedTransport();
  const compactStore = createAppStore(compactTransport);
  await compactStore.bootstrap();
  compactTransport.emitFact(
    envelope(
      14002,
      { kind: "budget_exhausted", meter, reason: { kind: "cost_ceiling" } },
      "th_local_1",
    ),
  );
  expect(compactStore.thread().status).toBe("budget_exhausted");
  runCommand(compactStore, findCommand("/compact")!);
  await flush();
  expect(compactStore.thread().status).toBe("idle");
  expect(
    compactStore.toasts().some((toast) => toast.variant === "success" && toast.message.includes("上下文已压缩")),
  ).toBe(true);
  compactStore.dispose();

  const resetTransport = new IsolatedTransport();
  const resetStore = createAppStore(resetTransport);
  await resetStore.bootstrap();
  resetTransport.emitFact(
    envelope(
      14003,
      { kind: "budget_exhausted", meter, reason: { kind: "max_retries_exceeded" } },
      "th_local_1",
    ),
  );
  resetTransport.emitFact(
    envelope(
      14004,
      {
        kind: "context_epoch_compacted",
        closed_epoch_id: "ep_1",
        end_seq: 14004,
        strategy: "manual",
        tokens_before: 1200,
        tokens_after: 300,
      },
      "th_local_1",
    ),
  );
  expect(resetStore.thread().status).toBe("idle");
  resetTransport.emitFact(
    envelope(
      14005,
      { kind: "budget_exhausted", meter, reason: { kind: "max_retries_exceeded" } },
      "th_local_1",
    ),
  );
  resetTransport.emitFact(
    envelope(
      14006,
      {
        kind: "context_epoch_opened",
        epoch_id: "ep_2",
        epoch_index: 2,
        model_id: "neutral",
        start_seq: 14006,
        open_reason: "compacted",
        rollup: {
          goal: "恢复",
          progress: [],
          decisions: [],
          verifications: [],
          open_questions: [],
        },
      },
      "th_local_1",
    ),
  );
  expect(resetStore.thread().status).toBe("idle");
  resetStore.dispose();
});
