// ~keep
// 无头单测覆盖：空态同帧退场（零旧 Mock 词）、EpochRollup 折叠、DecisionGate 批准与外端消隐、SurfacePayload 降级与 Watermark 去重。

import { expect, open, test } from "nsh/test";
import { createAppStore } from "./src/store";
import { MemoryMockTransport } from "./src/transport";

const GOAL = "目标 跑通 nsh TUI 与 Web 同源最小链路";

test("空态展示 Project 与 [[Thread]]，首条输入同帧退场切入对话流与工具输出", async () => {
  const app = await open("./App.tsx");

  expect(app.shows("id:empty-state")).toBe(true);
  expect(app.texts()).toContain("Project");
  expect(app.texts()).not.toContain("[[Workspace]]");

  await app.type("id:empty-input", "跑通链路");
  await app.submit("id:empty-input");

  expect(app.shows("id:empty-state")).toBe(false);
  expect(app.shows("id:transcript")).toBe(true);
  expect(app.texts()).toContain("跑通链路");
  expect(app.texts()).toContain("ok: 0 warnings");
});

test("里程碑卡片默认折叠，按下后展开 [[EpochRollup]]", async () => {
  const app = await open("./App.tsx");
  await app.type("id:empty-input", "看看里程碑");
  await app.submit("id:empty-input");

  expect(app.shows("id:epoch-card")).toBe(true);
  expect(app.texts()).toContain("▸");
  expect(app.texts()).not.toContain(GOAL);

  await app.press("id:epoch-trigger");

  expect(app.texts()).toContain("▾");
  expect(app.texts()).toContain(GOAL);

  await app.press("id:epoch-trigger");

  expect(app.texts()).toContain("▸");
  expect(app.texts()).not.toContain(GOAL);
});

test("一等 DecisionCard 批准后由 Fact::DecisionResolved 自动消隐", async () => {
  const app = await open("./App.tsx");
  await app.type("id:empty-input", "改一下 Footer");
  await app.submit("id:empty-input");

  expect(app.shows("id:decision-card-dec_tok_1")).toBe(true);
  expect(app.shows("id:decision-approve-dec_tok_1")).toBe(true);

  await app.press("id:decision-approve-dec_tok_1");

  expect(app.shows("id:decision-card-dec_tok_1")).toBe(false);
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
