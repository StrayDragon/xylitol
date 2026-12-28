// ~keep
// UI-001..033 回归：覆盖焦点/弹层、输入历史、编辑器、思考折叠、恢复裁决、本地媒体与客服端稳定性边界。

import { expect, open, test } from "nsh/test";
import { createAppStore, unwrapToolOutput } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { FactEnvelope } from "../../protocol";
import { findCommand } from "../../commands";
import { runCommand } from "../commandRunner";
import { tokenFromDraft } from "../completion";
import { completionWindow } from "../composerShared";
import { renderMermaidAscii } from "../../mermaid";
import { byId } from "../../ui";
import { COMPOSER_IDS } from "../Composer";
import { DOCK_IDS } from "../DockContainer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { FOOTER_IDS } from "../Footer";
import { TOP_TABS_IDS } from "../TopTabs";
import { DECISION_CARD_IDS } from "../DecisionCard";
import { OVERLAY_IDS } from "../overlays/ids";
import { STREAM_IDS } from "../stream/ids";
import { segmentAssistantMarkdown } from "../../mermaidDocument";
import { APP_TOOL_FIXTURE_IDS } from "./AppToolFixture";

const flush = async (): Promise<void> => {
  for (let index = 0; index < 12; index += 1) await Promise.resolve();
};

test("UI-001/002/003/004：S1 命令面板自动聚焦、过滤计数、居中限宽且 Esc 保留底层草稿", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "保留草稿");
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));

  const search = app.layout(byId(OVERLAY_IDS.paletteSearch));
  expect(search).not.toBeNull();
  expect(search!.x).toBeGreaterThan(0);
  expect(search!.y).toBeGreaterThan(0);
  expect(search!.width).toBeLessThan(1000);
  expect(app.shows(byId(OVERLAY_IDS.paletteShortcutInput))).toBe(false);
  for (const key of ["m", "o", "d", "e", "l"]) await app.keyboard.press(key);
  expect(app.value(byId(OVERLAY_IDS.paletteSearch))).toBe("model");
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toBe("保留草稿");
  expect(app.texts(byId(OVERLAY_IDS.paletteCommands)).join("")).toContain("命令（共 1 个）");

  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toBe("保留草稿");
  await app.keyboard.press("escape");
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toBe("保留草稿");
  app.dispose();
});

test("UI-005/015/017：S1 多行输入可见、命令一次提交与历史上下保留草稿", async () => {
  const app = await open("../../../App.tsx", { width: 1200, height: 700 });
  await app.type(byId(EMPTY_STATE_IDS.input), "第一行");
  const before = app.layout(byId(EMPTY_STATE_IDS.input));
  expect(before).not.toBeNull();
  await app.keyboard.press("ctrl+j");
  await app.type(byId(EMPTY_STATE_IDS.input), "第二行");
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toContain("第一行\n第二行");
  const after = app.layout(byId(EMPTY_STATE_IDS.input));
  expect(after).not.toBeNull();
  expect(after!.height).toBeGreaterThan(before!.height);

  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "新草稿");
  await app.keyboard.press("up");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("第一行\n第二行");
  await app.keyboard.press("down");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("新草稿");

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/help");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.helpSheet));
  expect(app.shows(byId(OVERLAY_IDS.helpSheet))).toBe(true);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.helpSheet))).toBe(false);
  app.dispose();
});

test("UI-008：编辑器承接草稿、Tab 不改写文本且关闭不重复拼接", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "abc");
  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModalEditor));
  expect(app.value(byId(OVERLAY_IDS.editorModalEditor))).toBe("abc");

  await app.type(byId(OVERLAY_IDS.editorModalEditor), "X");
  const edited = app.value(byId(OVERLAY_IDS.editorModalEditor));
  expect(edited).toContain("abc");
  expect(edited).toContain("X");
  await app.keyboard.press("tab");
  expect(app.value(byId(OVERLAY_IDS.editorModalEditor))).toBe(edited);
  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
  expect(app.shows(byId(OVERLAY_IDS.editorModal))).toBe(false);
  expect(app.value(byId(COMPOSER_IDS.input))).toBe(edited);

  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModalEditor));
  expect(app.value(byId(OVERLAY_IDS.editorModalEditor))).toBe(edited);
  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
  expect(app.value(byId(COMPOSER_IDS.input))).toBe(edited);
  app.dispose();
});

test("UI-011/026：模型选择器可搜索、空历史无 ~0k，切换后 Footer 与选择器跟随当前 epoch", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmInplace));
  const preflightText = app.texts(byId(OVERLAY_IDS.modelPreflight)).join("");
  expect(preflightText).toContain("无需重建缓存");
  expect(preflightText).not.toContain("~0k");

  await app.type(byId(OVERLAY_IDS.modelSearch), "alt");
  expect(app.shows(byId(OVERLAY_IDS.modelRow("alt-model")))).toBe(true);
  expect(app.shows(byId(OVERLAY_IDS.modelRow("neutral")))).toBe(false);
  await app.clear(byId(OVERLAY_IDS.modelSearch));

  await app.press(byId(OVERLAY_IDS.modelSelect("alt-model")));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmHandoff));
  await app.press(byId(OVERLAY_IDS.modelConfirmHandoff));
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.modelPicker)));
  expect(app.texts(byId(FOOTER_IDS.model)).join("")).toContain("Alt Model");

  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  expect(app.accessibility(byId(OVERLAY_IDS.modelSelect("alt-model")))?.selected).toBe(true);
  await app.keyboard.press("escape");
  app.dispose();
});

test("UI-016/017/027：运行态可输入/Steer/排队，Esc 取消收到终态并回 ready", async () => {
  const app = await open("./RunningFixture.tsx", { width: 1600, height: 1100 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始运行");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));

  await app.type(byId(COMPOSER_IDS.input), "运行中指令");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("运行中指令");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitUntil(() => app.texts().some((text) => text.includes("运行中指令")));
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("");

  await app.type(byId(COMPOSER_IDS.input), "稍后继续");
  await app.keyboard.press("alt+enter");
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_1")))).toBe(true);
  expect(app.texts(byId(COMPOSER_IDS.followupItem("follow_1"))).join("")).toContain(
    "稍后继续",
  );
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("");

  await app.type(byId(COMPOSER_IDS.input), "临时草稿");
  await app.keyboard.press("up");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("运行中指令");
  await app.keyboard.press("down");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("临时草稿");

  await app.keyboard.press("escape");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("临时草稿");
  await app.waitUntil(() => app.texts().some((text) => text.includes("轮次已取消：user_cancelled")));
  expect(app.texts(byId(FOOTER_IDS.status)).join("")).toContain("ready");
  expect(app.shows(byId(COMPOSER_IDS.followupPaused))).toBe(true);
  app.dispose();
});

test("UI-013：F6 在 Composer 与对话流间切换焦点并回到输入框", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始焦点");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "焦点草稿");
  await app.keyboard.press("f6");
  await app.keyboard.press("x");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("焦点草稿");
  await app.keyboard.press("f6");
  await app.keyboard.press("y");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("焦点草稿y");
  app.dispose();
});

test("UI-018/019/023/031/033：Ctrl+O 展开长输出了，实时思考不泄露且 Surface 参数完整", async () => {
  const app = await open("./AppToolFixture.tsx", { width: 1600, height: 1300 });
  await app.waitFor(byId(APP_TOOL_FIXTURE_IDS.root));
  await app.waitFor(byId(STREAM_IDS.execTrigger("tool:tc_long")));

  expect(app.texts().some((text) => text.includes("思考中"))).toBe(false);
  expect(app.texts()).not.toContain("已提交推理不应实时悬挂");
  expect(app.shows(byId(STREAM_IDS.execPreviewMore("tool:tc_long")))).toBe(true);
  expect(
    app.texts(byId(STREAM_IDS.execPreviewMore("tool:tc_long"))).join(""),
  ).toContain("还有 4 行");
  expect(app.accessibility(byId(STREAM_IDS.execTrigger("tool:tc_long")))?.expanded).toBe(
    false,
  );

  await app.keyboard.press("ctrl+o");
  await app.waitUntil(
    () =>
      app.accessibility(byId(STREAM_IDS.execTrigger("tool:tc_long")))?.expanded === true,
  );
  expect(app.texts(byId(STREAM_IDS.execOutput("tool:tc_long"))).join("")).toContain("5");
  await app.keyboard.press("ctrl+o");
  await app.waitUntil(
    () =>
      app.accessibility(byId(STREAM_IDS.execTrigger("tool:tc_long")))?.expanded === false,
  );

  await app.press("label:已思考");
  expect(app.texts()).toContain("已提交推理不应实时悬挂");

  const surfaceText = app.texts(byId(STREAM_IDS.toolRow("tool:tc_surface"))).join("");
  expect(surfaceText).toContain("巡检测试超长参数尾标");
  const all = app.texts().join("\n");
  expect(all).toContain("状态待恢复：exec driver inspect returned Unknown");
  expect(all.match(/状态待恢复/g)?.length ?? 0).toBe(1);
  app.dispose();
});

test("UI-024/032：窄屏隐藏 Dock 保留展开意图，放大恢复且跨栏移动内容跟随", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock("threads")));
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);

  let resized = false;
  try {
    await app.setViewport(600, 640);
    resized = true;
  } catch {
    // ~keep TUI target 的终端视口由 open(entry,{width,height}) 固定，不能运行时改尺寸。
  }
  if (resized) {
    expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
    await app.setViewport(1600, 900);
    expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);
  }

  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock("inspect")));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.press(byId(DOCK_IDS.move("left")));
  expect(app.texts(byId(DOCK_IDS.capsule("right", "primary"))).join("")).toContain("Threads");
  expect(app.texts(byId(DOCK_IDS.root("right"))).join("")).toContain("nsh 跨端主干");
  app.dispose();

  const stateStore = createAppStore(new MemoryMockTransport());
  await stateStore.bootstrap();
  stateStore.toggleDock("left");
  expect(stateStore.docks().left.open).toBe(true);
  stateStore.dispatchNav({ type: "RESIZE", viewportClass: "narrow", cols: 79 });
  expect(stateStore.docks().left.open).toBe(false);
  expect(stateStore.docks().left.openIntent).toBe(true);
  expect(stateStore.viewportCols()).toBe(79);
  stateStore.dispatchNav({ type: "RESIZE", viewportClass: "wide", cols: 120 });
  expect(stateStore.docks().left.open).toBe(true);
  expect(stateStore.docks().left.openIntent).toBe(true);
  stateStore.dispose();
});

test("UI-029：TUI @ 媒体补全与手动 @ 路径提交都补齐 CAS 附件", async () => {
  const first = await open("./MediaFixture.tsx", { width: 1200, height: 800 });
  await first.waitFor(byId(EMPTY_STATE_IDS.input));
  await first.type(byId(EMPTY_STATE_IDS.input), "开始");
  await first.submit(byId(EMPTY_STATE_IDS.input));
  await first.waitFor(byId(COMPOSER_IDS.input));
  await first.type(byId(COMPOSER_IDS.input), "@shot");
  await first.waitFor(byId(COMPOSER_IDS.completionItem("shot.png")));
  await first.press(byId(COMPOSER_IDS.completionItem("shot.png")));
  await first.waitUntil(() => first.texts().some((text) => text.includes("image/png")));
  expect(first.value(byId(COMPOSER_IDS.input))).toContain("@shot.png");
  await first.submit(byId(COMPOSER_IDS.input));
  await first.waitUntil(() => first.texts().some((text) => text.includes("图像")));
  first.dispose();

  const second = await open("./MediaFixture.tsx", { width: 1200, height: 800 });
  await second.waitFor(byId(EMPTY_STATE_IDS.input));
  await second.type(byId(EMPTY_STATE_IDS.input), "开始");
  await second.submit(byId(EMPTY_STATE_IDS.input));
  await second.waitFor(byId(COMPOSER_IDS.input));
  await second.type(byId(COMPOSER_IDS.input), "@shot.png ");
  await second.submit(byId(COMPOSER_IDS.input));
  await second.waitUntil(() => second.texts().some((text) => text.includes("图像")));
  second.dispose();
});

test("UI-030/031：Fork 只创建一次且恢复裁决提供三项明确收口", async () => {
  const forkApp = await open("./ForkThreadsFixture.tsx", { width: 1600, height: 900 });
  await forkApp.type(byId(EMPTY_STATE_IDS.input), "开始");
  await forkApp.submit(byId(EMPTY_STATE_IDS.input));
  await forkApp.type(byId(COMPOSER_IDS.input), "/model ");
  await forkApp.submit(byId(COMPOSER_IDS.input));
  await forkApp.waitFor(byId(OVERLAY_IDS.modelPicker));
  await forkApp.waitFor(byId(OVERLAY_IDS.modelForkInplace));
  await forkApp.press(byId(OVERLAY_IDS.modelForkInplace));
  await forkApp.waitUntil(() => !forkApp.shows(byId(OVERLAY_IDS.modelPicker)));
  await forkApp.waitUntil(() => forkApp.texts().some((text) => text.includes("已 Fork 新对话")));
  await forkApp.type(byId(COMPOSER_IDS.input), "/threads ");
  await forkApp.submit(byId(COMPOSER_IDS.input));
  await forkApp.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  expect(forkApp.shows(byId(OVERLAY_IDS.threadRow("th_local_fork_2")))).toBe(true);
  expect(forkApp.shows(byId(OVERLAY_IDS.threadRow("th_local_fork_3")))).toBe(false);
  forkApp.dispose();

  const app = await open("./RecoveryDecisionFixture.tsx", { width: 1600, height: 1100 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始审批");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(DECISION_CARD_IDS.card("dec_recovery")));
  expect(app.texts(byId(DECISION_CARD_IDS.title)).join("")).toContain("工具恢复裁决");
  for (const action of ["mark_completed", "mark_aborted", "replan_after_verify"] as const) {
    expect(app.shows(byId(DECISION_CARD_IDS.recovery("dec_recovery", action)))).toBe(true);
  }
  expect(app.texts()).toContain("标记已完成");
  expect(app.texts()).toContain("验证后重规划");
  expect(app.texts().some((text) => text.includes('["mark_completed"'))).toBe(false);

  const summaryInput = byId(DECISION_CARD_IDS.recoverySummary("dec_recovery"));
  await app.clear(summaryInput);
  await app.type(summaryInput, "已核对完成");
  await app.press(byId(DECISION_CARD_IDS.recovery("dec_recovery", "mark_completed")));
  await app.waitUntil(() => !app.shows(byId(DECISION_CARD_IDS.card("dec_recovery"))));
  expect(
    app.texts().some((text) => text.includes("恢复裁决 mark_completed（标记已完成：已核对完成）")),
  ).toBe(true);
  app.dispose();

  const replan = await open("./RecoveryDecisionFixture.tsx", { width: 1600, height: 1100 });
  await replan.type(byId(EMPTY_STATE_IDS.input), "开始审批");
  await replan.submit(byId(EMPTY_STATE_IDS.input));
  await replan.waitFor(byId(DECISION_CARD_IDS.card("dec_recovery")));
  await replan.press(byId(DECISION_CARD_IDS.recovery("dec_recovery", "replan_after_verify")));
  await replan.waitUntil(() => !replan.shows(byId(DECISION_CARD_IDS.card("dec_recovery"))));
  expect(
    replan.texts().some((text) => text.includes("恢复裁决 replan_after_verify（验证后重规划）")),
  ).toBe(true);
  replan.dispose();
});

test("辅助边界：全角标点补全触发、补全窗口裁剪、Web Mermaid 降级与主题/取消骨架", async () => {
  expect(tokenFromDraft("：@shot")).toBe("@shot");
  const rows = Array.from({ length: 12 }, (_, index) => ({
    key: `k_${index}`,
    label: `@file_${index}.ts`,
    description: "文件",
    tone: "success" as const,
    accept: `@file_${index}.ts `,
  }));
  expect(completionWindow(rows, 0, 4)).toEqual({ start: 0, rows: rows.slice(0, 4) });
  expect(completionWindow(rows, 9, 4).start).toBe(7);
  expect(completionWindow(rows, 11, 4).start).toBe(8);

  const mermaid = renderMermaidAscii("flowchart LR\nA[开始] -->|是| B[结束]", 80);
  expect(mermaid).not.toBeNull();
  expect(mermaid!.join("\n")).toContain("[开始]");
  expect(mermaid!.join("\n")).toContain("是");
  expect(renderMermaidAscii("NOT A DIAGRAM", 80)).toBeNull();
  const unwrapped = unwrapToolOutput(
    JSON.stringify({ exit_code: 0, output: "第一行\n第二行", truncated: false }),
  );
  expect(unwrapped.text).toBe("第一行\n第二行");
  expect(unwrapped.exitCode).toBe(0);
  expect(unwrapped.truncated).toBe(false);
  expect(unwrapToolOutput("plain output").text).toBe("plain output");
  const segments = segmentAssistantMarkdown(
    "m",
    "```mermaid\nflowchart LR\n  A&#40;开始&#41; --&gt; B&#60;结束&#62;\n```",
  );
  const mermaidSegment = segments[0];
  if (!mermaidSegment || mermaidSegment.kind !== "mermaid") {
    throw new Error("expected mermaid segment");
  }
  expect(mermaidSegment.source).toContain("A(开始) --> B<结束>");

  const store = createAppStore(new MemoryMockTransport());
  await store.bootstrap();
  store.dispatchNav({ type: "OPEN_OVERLAY", kind: "commandPalette" });
  const env: FactEnvelope = {
    global_seq: 1,
    thread_id: "th_other",
    thread_seq: 1,
    fact_id: "fact_other",
    fact_type: "user.input_accepted",
    schema_version: 1,
    correlation_id: "corr_other",
    created_at_ms: Date.now(),
    payload: {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "其它线程不应污染" },
      source: "tui",
    },
  };
  store.applyFact(env);
  expect(store.transcript().some((item) => item.text === "其它线程不应污染")).toBe(false);
  store.setThemeMode("dark");
  expect(store.themeMode()).toBe("dark");
  const theme = findCommand("/theme");
  expect(theme).not.toBeNull();
  store.setThemeMode("system");
  runCommand(store, theme!, []);
  expect(store.themeMode()).toBe("dark");
  runCommand(store, theme!, []);
  expect(store.themeMode()).toBe("light");
  store.dispose();
});

test("UI-022：回放还原历史 effort/耗时/tokens 且不被后续模型切换覆盖", async () => {
  const store = createAppStore(new MemoryMockTransport());
  await store.bootstrap();
  const threadId = store.thread().thread_id;
  const baseTime = Date.now();
  const env = (seq: number, payload: FactEnvelope["payload"]): FactEnvelope => ({
    global_seq: seq,
    thread_id: threadId,
    thread_seq: seq,
    fact_id: `fact_replay_${seq}`,
    fact_type: "fixture.replay",
    schema_version: 1,
    correlation_id: "corr_replay",
    created_at_ms: baseTime + seq * 100,
    payload,
  });
  store.applyFact(
    env(1, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "回放问题" },
      source: "tui",
    }),
  );
  store.applyFact(env(2, { kind: "turn_started" }));
  store.applyFact(
    env(3, {
      kind: "extension_fact",
      namespace: "debug.llm_trace",
      ext_type: "call",
      data: {
        epoch_id: "ep_1",
        step_index: 0,
        reasoning_effort: "low",
        duration_ms: 42,
        ok: true,
      },
    }),
  );
  store.applyFact(
    env(4, {
      kind: "llm_call_committed",
      step_index: 0,
      epoch_id: "ep_1",
      model_id: "neutral",
      assistant_text: { storage: "inline", text: "历史回答" },
      reasoning: { storage: "inline", text: "历史思考" },
      usage: {
        input_tokens: 10,
        output_tokens: 5,
        cache_read_tokens: 2,
        cache_write_tokens: 0,
        cost_micros: 7,
      },
      finish_reason: { reason: "stop" },
    }),
  );
  store.applyFact(env(5, { kind: "turn_completed", total_steps: 1 }));

  const assistant = store.transcript().find((item) => item.role === "assistant");
  expect(assistant?.reasoningEffort).toBe("low");
  expect(assistant?.reasoningDurationMs).toBe(42);
  expect(store.reasoningText()).toBe("");
  const summary = store.transcript().find((item) => item.systemKind === "turn_summary");
  expect((summary?.turnSummary?.totalTokens ?? 0) > 0).toBe(true);
  expect(store.meter().active_context_tokens_est).toBeGreaterThan(0);
  expect(store.meter().context_window_limit).toBeGreaterThan(0);

  store.activeReasoningEffort.set("high");
  expect(
    store.transcript().find((item) => item.role === "assistant")?.reasoningEffort,
  ).toBe("low");
  store.dispose();
});

test("UI-034：订阅代次隔离让旧退订不污染新订阅且丢弃跨线程事实", async () => {
  const transport = new MemoryMockTransport();
  const seenA: FactEnvelope[] = [];
  const seenB: FactEnvelope[] = [];
  const make = (thread: string, seq: number): FactEnvelope => ({
    global_seq: seq,
    thread_id: thread,
    thread_seq: seq,
    fact_id: `fact_${thread}_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr",
    created_at_ms: Date.now(),
    payload: {
      kind: "user_input_accepted",
      content: { storage: "inline", text: `${thread}-${seq}` },
      source: "tui",
    },
  });
  const handlers = (seen: FactEnvelope[]) => ({
    onFact: (env: FactEnvelope) => seen.push(env),
    onDelta: () => {},
    onPresenceSnapshot: () => {},
  });
  const offA = await transport.subscribe(0, "th_a", handlers(seenA));
  const offB = await transport.subscribe(0, "th_b", handlers(seenB));
  offA();
  transport.emitFact(make("th_a", 1));
  transport.emitFact(make("th_b", 2));
  expect(seenA.length).toBe(0);
  expect(seenB.map((env) => env.global_seq)).toEqual([2]);
  offB();
  transport.emitFact(make("th_b", 3));
  expect(seenB.length).toBe(1);
  await transport.attachThread(".");
  const store = createAppStore(transport);
  await store.bootstrap();
  store.applyFact(make("th_a", 4));
  expect(store.transcript().some((item) => item.text === "th_a-4")).toBe(false);
  store.dispose();
});

test("UI-035/036：提交失败回滚状态与幂等键跟随、恢复后重新提交可成功", async () => {
  class FlakyTransport extends MemoryMockTransport {
    failNext = true;
    keys: string[] = [];
    async submitInput(
      threadId: string,
      content: string,
      idempotencyKey: string,
      attachments?: Parameters<MemoryMockTransport["submitInput"]>[3],
    ): Promise<void> {
      this.keys.push(idempotencyKey);
      if (this.failNext) throw new Error("network down");
      return super.submitInput(threadId, content, idempotencyKey, attachments);
    }
  }
  const transport = new FlakyTransport();
  const store = createAppStore(transport);
  await store.bootstrap();
  const threadId = store.thread().thread_id;
  store.submit("第一次");
  await flush();
  expect(store.thread().status).toBe("idle");
  expect(store.nav().context.isRunning).toBe(false);
  expect(store.transcript().some((item) => item.isError && item.text.includes("提交失败"))).toBe(
    true,
  );
  expect(transport.keys.length).toBe(1);
  expect(store.transcript().some((item) => item.role === "user")).toBe(false);

  transport.failNext = false;
  store.submit("第二次");
  await flush();
  const user = store.transcript().find((item) => item.role === "user");
  expect(user?.text).toBe("第二次");
  expect(store.thread().status).toBe("idle");
  expect(transport.keys[1]).not.toBe(transport.keys[0]);
  store.dispose();

  const guardTransport = new MemoryMockTransport();
  const guardStore = createAppStore(guardTransport);
  await guardStore.bootstrap();
  guardStore.applyFact({
    global_seq: 50,
    thread_id: guardStore.thread().thread_id,
    thread_seq: 50,
    fact_id: "fact_guard_decision",
    fact_type: "decision.requested",
    schema_version: 1,
    correlation_id: "corr_guard",
    created_at_ms: Date.now(),
    payload: {
      kind: "decision_requested",
      decision_token: "dec_guard",
      tool_call_id: null,
      request_kind: "tool_execution",
      policy_hash: "policy_guard",
      expires_at_ms: Date.now() + 60_000,
      summary: {},
    },
  });
  expect(guardStore.thread().status).toBe("waiting_decision");
  guardStore.submit("等待决策时不应提交");
  await flush();
  expect(
    guardStore.transcript().some((item) => item.isError && item.text.includes("等待审批决策")),
  ).toBe(true);
  expect(guardStore.transcript().some((item) => item.role === "user")).toBe(false);
  guardStore.dispose();
});
