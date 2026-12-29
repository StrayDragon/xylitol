// ~keep
// 无头单测覆盖：空态同帧退场（零旧 Mock 词）、EpochRollup 折叠、DecisionGate 批准与外端消隐、SurfacePayload 降级与 Watermark 去重。

import { expect, open, test, type App } from "nsh/test";
import { APP_IDS, shouldShowConversation } from "./src/App";
import { createAppStore } from "./src/store";
import { MemoryMockTransport } from "./src/transport";
import type { AttachThreadResponse, SurfacePayload } from "./src/protocol";
import { byId } from "./src/ui";
import { COMPOSER_IDS } from "./src/components/Composer";
import { DECISION_CARD_IDS } from "./src/components/DecisionCard";
import { EMPTY_STATE_IDS } from "./src/components/EmptyState";
import { FOOTER_IDS } from "./src/components/Footer";
import { INSPECT_IDS } from "./src/components/inspect/ids";
import { STREAM_IDS } from "./src/components/stream/ids";
import { SURFACE_CARD_IDS } from "./src/components/SurfaceCard";
import { TOP_TABS_IDS } from "./src/components/TopTabs";
import { TRANSCRIPT_IDS } from "./src/components/Transcript";

test("空态展示项目/模型/工具概况与无内部术语，首条输入同帧退场切入对话流", async () => {
  const app = await open("./App.tsx");

  expect(app.shows(byId(EMPTY_STATE_IDS.root))).toBe(true);
  expect(app.texts()).toContain("项目");
  expect(app.texts()).toContain("xylitol");
  expect(app.texts()).toContain("Neutral");
  expect(app.texts()).toContain("MCP 2/3 就绪 · 5 个外部工具");
  expect(app.texts()).not.toContain("[[Thread]]");
  expect(app.texts()).not.toContain("[[Workspace]]");
  expect(app.shows(byId(TOP_TABS_IDS.root))).toBe(false);

  await app.type(byId(EMPTY_STATE_IDS.input), "跑通链路");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(EMPTY_STATE_IDS.root))).toBe(false);
  expect(app.shows(byId(TOP_TABS_IDS.root))).toBe(false);
  expect(app.shows(byId(TRANSCRIPT_IDS.root))).toBe(true);
  expect(app.texts()).toContain("跑通链路");
  expect(app.texts()).toContain("ok: 0 warnings");
  expect(app.texts().some((text) => text.includes("已完成 · 1 步"))).toBe(true);
});

test("压缩事件行按真实元数据展示摘要与近似 token，并在 Inspect 查看诚实审计", async () => {
  const app = await open("./App.tsx");
  await app.type(byId(EMPTY_STATE_IDS.input), "看看里程碑");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));

  await app.type(byId(COMPOSER_IDS.input), "/compact");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor("label:上下文已压缩");

  expect(
    app.texts().some((text) =>
      text.includes("上下文已压缩 · 约 12k tok → 约 3.4k tok"),
    ),
  ).toBe(true);
  expect(app.texts()).not.toContain("已完成上下文整理");

  await app.press("label:上下文已压缩");
  await app.waitFor("label:在 Inspect 查看完整记录");
  expect(app.texts()).toContain("已缩减 72%（保留约 28%）");
  expect(
    app.texts().some((text) => text.includes("约 12,000 → 约 3,400 tokens（估算）")),
  ).toBe(true);
  expect(
    app.texts().some((text) => text.includes("保留约 28%")),
  ).toBe(true);
  expect(app.texts()).toContain("已完成上下文整理，保留关键决策、约束、验证结果与下一步。");
  expect(app.texts().some((text) => text.includes("摘要调用实际用量（API 返回）：输入 12,480"))).toBe(
    true,
  );

  await app.press("label:在 Inspect 查看完整记录");
  await app.waitFor(byId(INSPECT_IDS.workspace));
  await app.waitFor(byId(INSPECT_IDS.compactionOperations));
  expect(app.texts()).toContain("Agent 操作");
  expect(app.texts()).toContain("程序保障");
  expect(app.texts()).toContain("与 LLM API 的实际沟通（摘要助手）");
  expect(
    app
      .texts()
      .some((text) =>
        text.includes("摘要分叉保留当前请求的 system、工具目录与消息前缀，只在尾部追加压缩指令。"),
      ),
  ).toBe(true);
  expect(app.texts().some((text) => text.includes("tools 1"))).toBe(true);
  expect(app.texts().some((text) => text.includes("不可变前缀消息 1 条"))).toBe(true);
  expect(
    app
      .texts()
      .some((text) => text.includes("触发：手动 /compact · 工具门：拒绝全部工具 · 前缀：保留原请求前缀")),
  ).toBe(true);
  expect(app.texts()).toContain("工具门裁决");
  expect(
    app
      .texts()
      .some((text) => text.includes("工具调用：请求 1 · 拒绝 1 · 临时执行 0 · 工具轮次 1")),
  ).toBe(true);
  expect(
    app
      .texts()
      .some((text) =>
        text.includes("第 1 轮 · read · 压缩模式拒绝执行（compaction_mode_tool_unavailable）"),
      ),
  ).toBe(true);
  expect(
    app
      .texts()
      .some((text) => text.includes("摘要分叉共 2 轮 API 调用，合计用量（确定值）：输入 12,480")),
  ).toBe(true);

  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
});

test("一等 DecisionCard 批准后由 Fact::DecisionResolved 自动消隐", async () => {
  const app = await open("./App.tsx");
  await app.type(byId(EMPTY_STATE_IDS.input), "改一下 Footer");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_tok_1")))).toBe(true);
  expect(app.shows(byId(DECISION_CARD_IDS.approve("dec_tok_1")))).toBe(true);

  await app.press(byId(DECISION_CARD_IDS.approve("dec_tok_1")));

  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_tok_1")))).toBe(false);
});

test("store 归约：外部 Fact::DecisionResolved 消隐、SurfacePayload 降级与 Watermark 去重", async () => {
  const transport = new MemoryMockTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  expect(store.pendingDecisions().length).toBe(1);

  transport.emitFact({
    global_seq: 99,
    thread_id: "th_local_1",
    thread_seq: 99,
    fact_id: "fact_99",
    fact_type: "decision.resolved",
    schema_version: 1,
    correlation_id: "corr_1",
    created_at_ms: 1_700_000_000_001,
    payload: {
      kind: "decision_resolved",
      decision_token: "dec_tok_1",
      outcome: { status: "approved" },
      actor: "web:c2",
    },
  });
  expect(store.pendingDecisions().length).toBe(0);

  const countBeforeDup = store.transcript().length;
  transport.emitFact({
    global_seq: 99,
    thread_id: "th_local_1",
    thread_seq: 99,
    fact_id: "fact_99",
    fact_type: "decision.resolved",
    schema_version: 1,
    correlation_id: "corr_1",
    created_at_ms: 1_700_000_000_001,
    payload: {
      kind: "decision_resolved",
      decision_token: "dec_tok_1",
      outcome: { status: "approved" },
      actor: "web:c2",
    },
  });
  expect(store.transcript().length).toBe(countBeforeDup);

  transport.emitFact({
    global_seq: 100,
    thread_id: "th_local_1",
    thread_seq: 100,
    fact_id: "fact_100",
    fact_type: "extension.fact",
    schema_version: 1,
    correlation_id: "corr_1",
    created_at_ms: 1_700_000_000_002,
    payload: {
      kind: "extension_fact",
      namespace: "ui.surface",
      ext_type: "surface.present",
      data: {
        surface_id: "surf_1",
        kind: "mcp_app",
        schema_version: 1,
        title: "预览面板",
        state_text: "status=ok",
        fallback_text: "TUI 文本降级摘要",
      },
    },
  });
  expect(store.surfaces().length).toBe(1);
  expect(store.surfaces()[0].fallback_text).toBe("TUI 文本降级摘要");
  store.dispose();
});

test("store 归约 ClientPresence：Attached 入场、Detached 离场与在线快照", async () => {
  const transport = new MemoryMockTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  expect(store.principal().role).toBe("admin");
  expect(store.isReadOnly()).toBe(false);
  expect(store.presences().length).toBe(1);

  transport.emitDelta({
    kind: "client_presence",
    thread_id: "th_local_1",
    client_id: "invite:inv_1@abcd1234",
    client_kind: "web:viewer",
    status: "attached",
  });
  expect(store.presences().length).toBe(2);
  const viewerEntry = store
    .presences()
    .find((entry) => entry.client_id === "invite:inv_1@abcd1234");
  expect(viewerEntry?.role).toBe("viewer");
  expect(viewerEntry?.actor_id).toBe("invite:inv_1");

  transport.emitDelta({
    kind: "client_presence",
    thread_id: "th_local_1",
    client_id: "invite:inv_1@abcd1234",
    client_kind: "web:viewer",
    status: "detached",
  });
  expect(store.presences().length).toBe(1);
  expect(
    store.presences().some((entry) => entry.client_id === "invite:inv_1@abcd1234"),
  ).toBe(false);
  store.dispose();
});

test("Viewer 主体只读：isReadOnly 且提交与审批不触发传输", async () => {
  const transport = new MemoryMockTransport({
    actor_id: "invite:inv_1",
    role: "viewer",
    scope: { kind: "all" },
    invite_id: "inv_1",
  });
  const store = createAppStore(transport);
  await store.bootstrap();
  expect(store.isReadOnly()).toBe(true);
  expect(store.principal().role).toBe("viewer");

  store.submit("不应提交");
  store.resolveDecision("dec_tok_1", true);
  expect(store.pendingDecisions().length).toBe(1);
  expect(store.transcript().length).toBe(0);
  store.dispose();
});

test("Footer 无框单行展示状态/模型/ctx/cache/费用，移除在线人数与只读徽章 chrome", async () => {
  const app = await open("./App.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(FOOTER_IDS.root))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.status))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.model))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.ctx))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.cache))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.cost))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.online))).toBe(false);
  expect(app.shows(byId(APP_IDS.viewerBadge))).toBe(false);
  const footerTexts = app.texts(byId(FOOTER_IDS.root));
  expect(footerTexts[0]).toMatch(/Neutral/);
  expect(footerTexts[0]).toMatch(/cache 65%/);
  expect(footerTexts[0]).toMatch(/\$0\.00/);
  expect(footerTexts[0]).not.toMatch(/MCP/);
});

test("Footer 窄屏仅保留状态警示与 cache%，隐藏宽屏模型/ctx/费用", async () => {
  const app = await open("./App.tsx", { width: 320, height: 640 });
  expect(app.shows(byId(FOOTER_IDS.root))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.status))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.alert))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.cache))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.model))).toBe(false);
  expect(app.shows(byId(FOOTER_IDS.ctx))).toBe(false);
  expect(app.shows(byId(FOOTER_IDS.cost))).toBe(false);
  expect(app.shows(byId(FOOTER_IDS.online))).toBe(false);
  expect(app.shows(byId(APP_IDS.viewerBadge))).toBe(false);
  expect(app.texts(byId(FOOTER_IDS.root))[0]).toMatch(/cache 65%/);
  expect(app.texts(byId(FOOTER_IDS.root))[0]).toMatch(/待决策×1/);
});

test("Viewer 界面移除只读徽章 chrome，同时隐藏输入器并禁用审批/写控件", async () => {
  const app = await open("./App.tsx", {
    storage: {
      "xylitol.preview.principal": JSON.stringify({
        actor_id: "invite:inv_ui",
        role: "viewer",
        scope: { kind: "all" },
        invite_id: "inv_ui",
      }),
    },
  });
  expect(app.shows(byId(APP_IDS.viewerBadge))).toBe(false);
  expect(app.shows(byId(FOOTER_IDS.online))).toBe(false);
  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_tok_1")))).toBe(true);
  expect(app.shows(byId(DECISION_CARD_IDS.approve("dec_tok_1")))).toBe(false);
  expect(app.shows(byId(DECISION_CARD_IDS.deny("dec_tok_1")))).toBe(false);
  expect(app.shows(byId(COMPOSER_IDS.input))).toBe(false);
  expect(app.shows(byId(EMPTY_STATE_IDS.input))).toBe(false);
  expect(app.texts().some((text) => text.includes("只读围观"))).toBe(true);
});

// ---- F4：声明式 SurfaceCard 交互、Viewer 禁用与 TUI 富视图降级 ---- ~keep

const SURFACE_FIXTURE = {
  surface_id: "surf_ui",
  kind: "schema",
  schema_version: 1,
  revision: 1,
  title: "发布清单",
  state_text: "发布清单\n- [ ] 写测试\n优先级: high\n备注: ",
  fallback_text: "发布清单降级",
  blocks: [
    { type: "markdown", text: "发布前确认" },
    { type: "kv", items: [["负责人", "alice"]] },
    {
      type: "checklist",
      id: "todo",
      items: [{ id: "a", text: "写测试", checked: false }],
    },
    {
      type: "select",
      id: "prio",
      label: "优先级",
      options: [
        { value: "high", label: "高" },
        { value: "low", label: "低" },
      ],
      selected: "high",
    },
    { type: "input", id: "note", label: "备注", value: "", placeholder: "补充说明" },
    {
      type: "table",
      headers: ["阶段", "状态"],
      rows: [["实现", "进行中"]],
    },
  ],
  actions: [{ id: "submit", label: "提交", prompt: "按清单继续" }],
  html: { storage: "inline", text: "<!doctype html><html><body>rich</body></html>" },
  data: {},
};

function surfaceStorage(principal?: Record<string, unknown>): Record<string, string> {
  const storage: Record<string, string> = {
    "xylitol.preview.surfaces": JSON.stringify([SURFACE_FIXTURE]),
  };
  if (principal) storage["xylitol.preview.principal"] = JSON.stringify(principal);
  return storage;
}

test("SurfaceCard 声明式交互：清单/选择/输入静默补丁并带修订锚点提交动作", async () => {
  const app = await open("./App.tsx", { storage: surfaceStorage() });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(SURFACE_CARD_IDS.card("surf_ui")))).toBe(true);
  expect(app.texts()).toContain("发布清单");
  expect(app.texts()).toContain("发布前确认");
  expect(app.texts()).toContain("负责人");
  expect(app.texts()).toContain("alice");
  expect(app.texts()).toContain("阶段");
  expect(app.texts()).toContain("状态");
  expect(app.texts()).toContain("实现");
  expect(app.texts()).toContain("进行中");

  await app.press(byId(SURFACE_CARD_IDS.check("surf_ui", "todo", "a")));
  expect(app.texts().some((text) => text.includes("- [x] 写测试"))).toBe(true);

  await app.press(byId(SURFACE_CARD_IDS.select("surf_ui", "prio", "low")));
  expect(app.texts().some((text) => text.includes("优先级: low"))).toBe(true);

  await app.type(byId(SURFACE_CARD_IDS.input("surf_ui", "note")), "已补充");
  await app.submit(byId(SURFACE_CARD_IDS.input("surf_ui", "note")));
  expect(app.texts().some((text) => text.includes("备注: 已补充"))).toBe(true);

  await app.press(byId(SURFACE_CARD_IDS.action("surf_ui", "submit")));
  expect(
    app.texts().some((text) => text.includes("[surface:surf_ui@rev4] 按清单继续")),
  ).toBe(true);
});

test("Viewer 的 SurfaceCard 全部交互控件禁用并展示只读徽章", async () => {
  const app = await open("./App.tsx", {
    storage: surfaceStorage({
      actor_id: "invite:inv_ui",
      role: "viewer",
      scope: { kind: "all" },
      invite_id: "inv_ui",
    }),
  });
  expect(app.shows(byId(SURFACE_CARD_IDS.card("surf_ui")))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.viewerBadge("surf_ui")))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.check("surf_ui", "todo", "a")))).toBe(true);
  expect(app.enabled(byId(SURFACE_CARD_IDS.check("surf_ui", "todo", "a")))).toBe(false);
  expect(app.enabled(byId(SURFACE_CARD_IDS.select("surf_ui", "prio", "low")))).toBe(false);
  expect(app.enabled(byId(SURFACE_CARD_IDS.input("surf_ui", "note")))).toBe(false);
  expect(app.enabled(byId(SURFACE_CARD_IDS.action("surf_ui", "submit")))).toBe(false);
});

test("含 html 的 Surface 在 TUI 降级为状态文本、动作与提示且不展示富视图入口", async () => {
  const app = await open("./App.tsx", { storage: surfaceStorage() });
  await app.type(byId(EMPTY_STATE_IDS.input), "看看富视图");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(SURFACE_CARD_IDS.rich("surf_ui")))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.richFallbackNotice("surf_ui")))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.stateText("surf_ui")))).toBe(true);
  expect(app.texts().some((text) => text.includes("发布清单"))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.action("surf_ui", "submit")))).toBe(true);
  const richOpen = app.shows(byId(SURFACE_CARD_IDS.richOpen("surf_ui")));
  const richTicket = app.shows(byId(SURFACE_CARD_IDS.richTicket("surf_ui")));
  expect(richOpen !== richTicket).toBe(true);
});

class EmptyDecisionsTransport extends MemoryMockTransport {
  async attachThread(projectRoot: string): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot);
    return { ...base, pending_decisions: [] };
  }
}

test("Viewer 待审批为零但收到 Surface 事实时仍应进入会话视图", async () => {
  const transport = new EmptyDecisionsTransport({
    actor_id: "invite:inv_surface",
    role: "viewer",
    scope: { kind: "all" },
    invite_id: "inv_surface",
  });
  const store = createAppStore(transport);
  await store.bootstrap();
  expect(store.pendingDecisions().length).toBe(0);
  expect(store.surfaces().length).toBe(0);
  expect(store.transcript().length).toBe(0);
  expect(store.isReadOnly()).toBe(true);
  expect(shouldShowConversation(store)).toBe(false);

  const surface: SurfacePayload = {
    surface_id: "surf_viewer",
    kind: "schema",
    schema_version: 1,
    revision: 1,
    title: "只读面板",
    state_text: "只读状态",
    fallback_text: "只读降级",
    blocks: [],
    actions: [],
    data: {},
  };
  transport.emitFact({
    global_seq: 50,
    thread_id: "th_local_1",
    thread_seq: 50,
    fact_id: "fact_50",
    fact_type: "extension.fact",
    schema_version: 1,
    correlation_id: "corr_1",
    created_at_ms: 1_700_000_000_010,
    payload: {
      kind: "extension_fact",
      namespace: "ui.surface",
      ext_type: "upsert",
      data: surface as unknown as Record<string, unknown>,
    },
  });
  expect(store.surfaces().length).toBe(1);
  expect(shouldShowConversation(store)).toBe(true);
  store.dispose();
});

test("openRichView 透传标题且 dispose 关闭全部富视图", async () => {
  const transport = new MemoryMockTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  const surface: SurfacePayload = {
    surface_id: "surf_rich_p2",
    kind: "html",
    schema_version: 1,
    revision: 1,
    title: "富视图标题",
    state_text: "富视图状态",
    fallback_text: "富视图降级",
    blocks: [],
    actions: [],
    html: { storage: "inline", text: "<!doctype html><html></html>" },
    data: {},
  };
  transport.emitFact({
    global_seq: 60,
    thread_id: "th_local_1",
    thread_seq: 60,
    fact_id: "fact_60",
    fact_type: "extension.fact",
    schema_version: 1,
    correlation_id: "corr_1",
    created_at_ms: 1_700_000_000_020,
    payload: {
      kind: "extension_fact",
      namespace: "ui.surface",
      ext_type: "upsert",
      data: surface as unknown as Record<string, unknown>,
    },
  });
  const opened: Array<{ title?: string }> = [];
  const closed: string[] = [];
  const globals = globalThis as unknown as { parent?: unknown };
  const originalParent = globals.parent;
  globals.parent = {
    __xylitolOverlay: {
      open: (options: { title?: string }) => {
        opened.push(options);
      },
      update: () => {},
      close: (surfaceId: string) => {
        closed.push(surfaceId);
      },
    },
  };
  try {
    await store.openRichView(store.surfaces()[0]);
    expect(opened.length).toBe(1);
    expect(opened[0].title).toBe("富视图标题");
    store.dispose();
    expect(closed).toContain("surf_rich_p2");
  } finally {
    globals.parent = originalParent;
  }
});

test("SurfaceCard 响应式更新：块类型替换与外部 input 补丁", async () => {
  const thread = {
    thread_id: "th_host",
    session_id: "sess_host",
    project_root: ".",
    status: "idle",
    head_thread_seq: 0,
    active_epoch_id: null,
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    title: "host",
  };
  let app: App;
  try {
    app = await open("./App.tsx", {
      host: {
        handlers: {
          "thread.attach": () => ({
            thread,
            active_epoch: null,
            pending_decisions: [],
          }),
          "thread.submit": () => ({ outcome: "accepted" }),
          "thread.cancel": () => ({ cancelled: false }),
          "decision.resolve": () => ({ result: "ok" }),
          "session.get": () => ({
            session_id: "sess_host",
            primary_thread_id: "th_host",
            thread_ids: ["th_host"],
            project_root: ".",
            title: "host",
          }),
          "mcp.status": () => [],
          "stream.subscribe": () => ({ subscribed: true, active_presences: [] }),
          "surface.patch": () => null,
        },
      },
    });
  } catch (err) {
    if (
      err !== null &&
      typeof err === "object" &&
      (err as { code?: unknown }).code === "ERR_NSH_TEST_UNSUPPORTED"
    ) {
      // ~keep 目标平台不支持 host.handlers 时跳过宿主桥测试，无头套件已覆盖同一断言。
      return;
    }
    throw err;
  }
  let seq = 0;
  const sendFact = async (payload: Record<string, unknown>) => {
    seq += 1;
    await app.host.send("host.fact", {
      global_seq: seq,
      thread_id: "th_host",
      thread_seq: seq,
      fact_id: `fact_host_${seq}`,
      fact_type: "extension.fact",
      schema_version: 1,
      correlation_id: "corr_host",
      created_at_ms: 1_700_000_000_000,
      payload,
    });
  };
  const surface = (revision: number, blocks: unknown[], stateText: string) => ({
    surface_id: "surf_host",
    kind: "schema",
    schema_version: 1,
    revision,
    title: "宿主视图",
    state_text: stateText,
    fallback_text: "宿主降级",
    blocks,
    actions: [],
    data: {},
  });
  const inputBlock = {
    type: "input",
    id: "note",
    label: "备注",
    value: "初始",
    placeholder: "输入",
  };

  await sendFact({
    kind: "user_input_accepted",
    content: { storage: "inline", text: "开始" },
    source: "test",
  });
  await sendFact({
    kind: "extension_fact",
    namespace: "ui.surface",
    ext_type: "upsert",
    data: surface(1, [{ type: "markdown", text: "第一块" }, inputBlock], "初始状态"),
  });
  expect(app.shows(byId(SURFACE_CARD_IDS.card("surf_host")))).toBe(true);
  expect(app.texts()).toContain("第一块");

  await sendFact({
    kind: "extension_fact",
    namespace: "ui.surface",
    ext_type: "upsert",
    data: surface(
      2,
      [
        {
          type: "checklist",
          id: "todo",
          items: [{ id: "a", text: "切换后", checked: false }],
        },
        inputBlock,
      ],
      "切换后",
    ),
  });
  expect(app.shows(byId(SURFACE_CARD_IDS.check("surf_host", "todo", "a")))).toBe(true);
  expect(app.texts()).not.toContain("第一块");

  await sendFact({
    kind: "extension_fact",
    namespace: "ui.surface",
    ext_type: "patch",
    data: surface(
      3,
      [
        {
          type: "checklist",
          id: "todo",
          items: [{ id: "a", text: "切换后", checked: false }],
        },
        { ...inputBlock, value: "外部写入" },
      ],
      "外部写入",
    ),
  });
  expect(app.value(byId(SURFACE_CARD_IDS.input("surf_host", "note")))).toBe("外部写入");
});
