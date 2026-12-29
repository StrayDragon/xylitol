// ~keep
// 流模块单测：ToolRenderer 分发、滚动状态机、CAS 尾读续读、Mermaid 渲染缓存、灯箱缩放与 6 原子模块 UI 闭环。

import { expect, open, test } from "nsh/test";
import {
  createInitialNavigationState,
  transitionNavigation,
} from "../../navigation";
import {
  createUiExtensionRegistry,
  resolveToolRenderer,
} from "../../registry";
import { formatFooterMetrics } from "../../selectors";
import {
  createAppStore,
  TOOL_PREVIEW_MAX_CHARS,
  TOOL_PREVIEW_MAX_LINES,
} from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { FactEnvelope, FactPayload } from "../../protocol";
import {
  mermaidAvailableCols,
  mermaidBaseKey,
  mermaidBlockUiKey,
  mermaidOpenKey,
  mermaidRenderKey,
  mermaidSourceHash,
  mermaidUiKey,
  segmentAssistantMarkdown,
  type AssistantSegment,
  type MermaidSegment,
} from "../../mermaidDocument";
import { formatBytes, formatElapsed, modalityOf } from "./helpers";
import { byId } from "../../ui";
import { TOP_TABS_IDS } from "../TopTabs";
import { TRANSCRIPT_IDS } from "../Transcript";
import { STREAM_IDS } from "./ids";
import {
  injectPeleTheme,
  peleThemeVars,
  renderMermaidRaw,
  sliceMermaidStreamSource,
} from "../../mermaid";
import {
  STREAM_FIXTURE_IDS,
  STREAM_FIXTURE_ITEM_IDS,
} from "./__tests__/StreamFixture";
import {
  MERMAID_WIDTH_FIXTURE_IDS,
  MERMAID_WIDTH_FIXTURE_UI_KEY,
  MERMAID_STREAM_FIXTURE_UI_KEY,
  MERMAID_STREAM_FIXTURE_SOURCE,
} from "./__tests__/MermaidWidthFixture";
import { LARGE_OUTPUT_FIXTURE_IDS } from "./__tests__/LargeOutputStreamFixture";
import { LARGE_STATIC_OUTPUT_FIXTURE_IDS } from "./__tests__/LargeStaticOutputFixture";
import { EXEC_BOUNDS_FIXTURE_IDS } from "./__tests__/ExecBoundsFixture";
import { MERMAID_CACHE_LIMIT } from "../../store/mediaAndMermaid";

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: "th_local_1",
    thread_seq: seq,
    fact_id: `fact_stream_${seq}`,
    fact_type: "stream.test",
    schema_version: 1,
    correlation_id: "corr_stream",
    created_at_ms: 1_700_000_000_000,
    payload,
  };
}

function onlyMermaid(segments: AssistantSegment[]): MermaidSegment[] {
  return segments.filter((segment): segment is MermaidSegment => segment.kind === "mermaid");
}

test("toolRenderers 按内置类型、mcp/$skill 与扩展注册表分发", () => {
  expect(resolveToolRenderer("read")).toMatchObject({ source: "builtin", kind: "readOnly" });
  expect(resolveToolRenderer("edit")).toMatchObject({ source: "builtin", kind: "edit" });
  expect(resolveToolRenderer("edit_guided")).toMatchObject({ source: "builtin", kind: "edit" });
  expect(resolveToolRenderer("write")).toMatchObject({ source: "builtin", kind: "write" });
  expect(resolveToolRenderer("bash")).toMatchObject({ source: "builtin", kind: "exec" });
  expect(resolveToolRenderer("shell")).toMatchObject({ source: "builtin", kind: "exec" });
  expect(resolveToolRenderer("run_code")).toMatchObject({ source: "builtin", kind: "codeMode" });
  expect(resolveToolRenderer("surface")).toMatchObject({ source: "builtin", kind: "surface" });
  expect(resolveToolRenderer("mcp:context7.query_docs")).toMatchObject({
    source: "builtin",
    kind: "mcp",
  });
  expect(resolveToolRenderer("$xylitol-dev")).toMatchObject({ source: "builtin", kind: "skill" });
  expect(resolveToolRenderer("unknown_tool")).toMatchObject({
    source: "fallback",
    kind: "fallback",
  });
  const registry = createUiExtensionRegistry([
    {
      id: "ext.search",
      name: "Search",
      version: "1.0.0",
      toolRenderers: [{ id: "tool.web_search", wireName: "web_search", title: "Search" }],
    },
  ]);
  expect(resolveToolRenderer("web_search", registry)).toMatchObject({
    source: "extension",
    kind: "extension",
    title: "Search",
  });
});

test("已完成无错误的工具/执行/差异块带 frost-green success 左侧竖条，错误块保持 danger", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 4000 });
  const successSelectors = [
    STREAM_IDS.diffRow("tool:tc_edit"),
    STREAM_IDS.toolRow("tool:tc_mcp"),
  ];
  const errorStyle = view.viewStyle(byId(STREAM_IDS.execBand("tool:tc_bash")));
  expect(errorStyle).not.toBeNull();
  expect(errorStyle!.borderWidths?.[3] ?? 0).toBeGreaterThan(0);
  for (const selector of successSelectors) {
    const style = view.viewStyle(byId(selector));
    expect(style).not.toBeNull();
    expect(style!.borderWidths?.[3] ?? 0).toBeGreaterThan(0);
    expect(style!.borderColors?.[3] ?? "").not.toBe(errorStyle!.borderColors?.[3] ?? "");
  }
  const runCodeStyle = view.viewStyle(byId(STREAM_IDS.execBand("tool:tc_rc")));
  expect(runCodeStyle).not.toBeNull();
  expect(runCodeStyle!.borderWidths?.[3] ?? 0).toBeGreaterThan(0);
  expect(runCodeStyle!.borderColors?.[3] ?? "").not.toBe(errorStyle!.borderColors?.[3] ?? "");
});

test("Mermaid 有序分段：原位 Markdown/Mermaid、逐块门控、长闭合围栏与四反引号嵌套", () => {
  const itemId = "item_1";
  const source = [
    "正文",
    "",
    "```mermaid",
    "flowchart LR",
    "  A --> B",
    "```",
    "",
    "中间正文",
    "",
    "```mermaid",
    "FAIL",
    "```",
    "",
    "尾部",
  ].join("\n");
  const segments = segmentAssistantMarkdown(itemId, source);
  expect(segments.map((segment) => segment.kind)).toEqual([
    "markdown",
    "mermaid",
    "markdown",
    "mermaid",
    "markdown",
  ]);
  expect(segments.map((segment) => segment.ordinal)).toEqual([0, 1, 2, 3, 4]);
  expect(
    segments
      .filter((segment) => segment.kind === "markdown")
      .map((segment) => (segment.kind === "markdown" ? segment.text : "")),
  ).toEqual(["正文", "中间正文", "尾部"]);
  expect(segments[0].kind === "markdown" && segments[0].atEnd).toBe(false);
  expect(segments[2].kind === "markdown" && segments[2].atEnd).toBe(false);
  expect(segments[4].kind === "markdown" && segments[4].atEnd).toBe(true);
  expect(new Set(segments.map((segment) => segment.id)).size).toBe(segments.length);
  const blocks = onlyMermaid(segments);
  expect(blocks).toHaveLength(2);
  expect(blocks.map((block) => block.mermaidOrdinal)).toEqual([0, 1]);
  expect(blocks[0].source).toBe("flowchart LR\n  A --> B");
  expect(blocks[0].open).toBe(false);
  expect(blocks[1].source).toBe("FAIL");
  expect(blocks[1].open).toBe(false);

  // ~keep 逐块门控：已闭合图先渲染，后续未闭合图独立为生成中分段，不阻塞前图与中间正文。
  const halfClosed = [
    "开头",
    "```mermaid",
    "flowchart LR",
    "  A --> B",
    "```",
    "",
    "中段",
    "",
    "```mermaid",
    "flowchart TD",
    "  P --&gt; Q",
  ].join("\n");
  const streamingSegments = segmentAssistantMarkdown("item_h", halfClosed);
  expect(streamingSegments.map((segment) => segment.kind)).toEqual([
    "markdown",
    "mermaid",
    "markdown",
    "mermaid",
  ]);
  const streamingBlocks = onlyMermaid(streamingSegments);
  expect(streamingBlocks[0].open).toBe(false);
  expect(streamingBlocks[1].open).toBe(true);
  expect(streamingBlocks[1].source).toBe("flowchart TD\n  P --> Q");
  expect(
    streamingSegments[2].kind === "markdown" && streamingSegments[2].atEnd,
  ).toBe(false);

  const longClosing = segmentAssistantMarkdown(
    "item_l",
    ["```mermaid", "flowchart LR", "  A --> B", "````", ""].join("\n"),
  );
  expect(longClosing.map((segment) => segment.kind)).toEqual(["mermaid"]);
  const longClosingBlock = onlyMermaid(longClosing)[0];
  expect(longClosingBlock.open).toBe(false);
  expect(longClosingBlock.source).toBe("flowchart LR\n  A --> B");

  const nested = [
    "````markdown",
    "```mermaid",
    "flowchart LR",
    "A --> B",
    "```",
    "````",
  ].join("\n");
  const nestedSegments = segmentAssistantMarkdown("item_nested", nested);
  expect(nestedSegments).toHaveLength(1);
  expect(nestedSegments[0].kind).toBe("markdown");
  expect(
    nestedSegments[0].kind === "markdown" && nestedSegments[0].text.includes("```mermaid"),
  ).toBe(true);
  expect(onlyMermaid(nestedSegments)).toHaveLength(0);

  const notMermaid = segmentAssistantMarkdown(
    "item_lang",
    ["```mermaidXYZ", "A --> B", "```"].join("\n"),
  );
  expect(onlyMermaid(notMermaid)).toHaveLength(0);
  expect(notMermaid.every((segment) => segment.kind === "markdown")).toBe(true);
  const infoSuffix = segmentAssistantMarkdown(
    "item_info",
    ["```mermaid extra", "flowchart LR", "A --> B", "```"].join("\n"),
  );
  expect(onlyMermaid(infoSuffix)).toHaveLength(1);

  const consecutive = segmentAssistantMarkdown(
    "item_c",
    ["```mermaid", "A --> B", "```", "```mermaid", "C --> D", "```"].join("\n"),
  );
  expect(consecutive.map((segment) => segment.kind)).toEqual(["mermaid", "mermaid"]);
  expect(onlyMermaid(consecutive)[1].source).toBe("C --> D");
  const decoded = onlyMermaid(
    segmentAssistantMarkdown(
      "item_entity",
      "```mermaid\nflowchart LR\n  A&#40;开始&#41; --&gt; B&#60;结束&#62;\n```",
    ),
  );
  expect(decoded[0].source).toContain("A(开始) --> B<结束>");

  expect(modalityOf("image/png")).toBe("image");
  expect(modalityOf("application/pdf")).toBe("pdf");
  expect(modalityOf("audio/mp4")).toBe("audio");
  expect(modalityOf("video/mp4")).toBe("video");
  expect(modalityOf("text/plain")).toBe("file");
  expect(formatBytes(184 * 1024)).toBe("184.0 KiB");
  expect(formatElapsed(2500)).toBe("2.5s");
});

test("Mermaid 稳定键与可用列宽：ASCII 按宽度、SVG 免宽度、仅扣除可见 Dock", () => {
  const source = "flowchart LR\nA-->B";
  const hash = mermaidSourceHash(source);
  expect(hash.endsWith(`-${source.length}`)).toBe(true);
  expect(mermaidUiKey(source, 2)).toBe(`${hash}:2`);
  expect(mermaidOpenKey("item_1", 1)).toBe("open:item_1:1");
  expect(mermaidBaseKey(source, "ascii")).toBe(`${hash}:ascii`);
  expect(mermaidRenderKey(source, 60, "ascii")).toBe(`${hash}:ascii:60`);
  expect(mermaidRenderKey(source, 80, "ascii")).not.toBe(
    mermaidRenderKey(source, 60, "ascii"),
  );
  expect(mermaidRenderKey(source, 60, "svg")).toBe(`${hash}:svg`);
  expect(mermaidRenderKey(source, 160, "svg")).toBe(
    mermaidRenderKey(source, 60, "svg"),
  );
  const closedText = ["```mermaid", source, "```"].join("\n");
  const liveBlock = onlyMermaid(segmentAssistantMarkdown("stream:live", closedText))[0];
  const finalBlock = onlyMermaid(segmentAssistantMarkdown("item_final", closedText))[0];
  expect(mermaidBlockUiKey(liveBlock, "stream:live")).toBe(
    mermaidBlockUiKey(finalBlock, "item_final"),
  );
  expect(mermaidBlockUiKey(liveBlock, "stream:live")).toBe(mermaidUiKey(source, 0));
  const openBlock = onlyMermaid(
    segmentAssistantMarkdown("stream:live", ["```mermaid", source].join("\n")),
  )[0];
  expect(mermaidBlockUiKey(openBlock, "stream:live")).toBe(
    mermaidOpenKey("stream:live", 0),
  );
  expect(
    mermaidAvailableCols({
      viewportCols: 120,
      docksVisible: false,
      leftOpen: true,
      rightOpen: true,
      leftWidth: 28,
      rightWidth: 28,
    }),
  ).toBe(116);
  expect(
    mermaidAvailableCols({
      viewportCols: 120,
      docksVisible: true,
      leftOpen: true,
      rightOpen: false,
      leftWidth: 28,
      rightWidth: 28,
    }),
  ).toBe(88);
  expect(
    mermaidAvailableCols({
      viewportCols: 120,
      docksVisible: true,
      leftOpen: true,
      rightOpen: true,
      leftWidth: 28,
      rightWidth: 28,
    }),
  ).toBe(60);
  expect(
    mermaidAvailableCols({
      viewportCols: 30,
      docksVisible: false,
      leftOpen: false,
      rightOpen: false,
      leftWidth: 28,
      rightWidth: 28,
    }),
  ).toBe(26);
  expect(
    mermaidAvailableCols({
      viewportCols: 10,
      docksVisible: false,
      leftOpen: false,
      rightOpen: false,
      leftWidth: 28,
      rightWidth: 28,
    }),
  ).toBe(20);
});

test("SCROLL_DETACH / STREAM_APPEND / JUMP_TO_BOTTOM 与 Footer 窄屏警示归约", () => {
  let state = createInitialNavigationState();
  expect(state.context.isPinnedToBottom).toBe(true);
  state = transitionNavigation(state, { type: "SCROLL_DETACH" }).state;
  expect(state.context.isPinnedToBottom).toBe(false);
  state = transitionNavigation(state, { type: "STREAM_APPEND" }).state;
  expect(state.context.unreadStreamCount).toBe(1);
  state = transitionNavigation(state, { type: "JUMP_TO_BOTTOM" }).state;
  expect(state.context.isPinnedToBottom).toBe(true);
  expect(state.context.unreadStreamCount).toBe(0);

  expect(createInitialNavigationState().context.diffLayout).toBe("split");
  const narrow = transitionNavigation(createInitialNavigationState(), {
    type: "RESIZE",
    viewportClass: "narrow",
  }).state;
  expect(narrow.context.diffLayout).toBe("unified");
  const wide = transitionNavigation(narrow, {
    type: "RESIZE",
    viewportClass: "wide",
  }).state;
  expect(wide.context.diffLayout).toBe("split");

  const metrics = formatFooterMetrics({
    threadStatus: "waiting_decision",
    activeModelId: "neutral",
    models: { default_model_id: "neutral", profiles: [], models: [] },
    meter: {
      total_input_tokens: 100,
      total_output_tokens: 20,
      total_cached_tokens: 65,
      total_cost_micros: 0,
      active_context_tokens_est: 0,
      elapsed_ms: 0,
    },
    pendingDecisionCount: 1,
    connectionState: "reconnecting",
  });
  expect(metrics.narrowAlert).toBe("重连中");
  expect(metrics.cachePercent).toBe(65);
  expect(metrics.statusTone).toBe("warning");
});

test("store CAS 尾读/续读、Mermaid 本地同步双引擎缓存与宽度保留、灯箱缩放", async () => {
  const transport = new MemoryMockTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  const put = await transport.putCasBlob({
    data_base64: btoa("hello world"),
    content_type: "text/plain",
  });
  transport.emitFact(
    envelope(5001, {
      kind: "tool_call_completed",
      tool_call_id: "tc_tail",
      wire_name: "bash",
      is_error: false,
      output: {
        storage: "cas",
        blake3: put.cas_ref.blake3,
        byte_len: put.cas_ref.byte_len,
        preview: "hello ",
        content_type: "text/plain",
        truncated: true,
      },
    }),
  );
  const more = await store.readCasMore("tc_tail", 5);
  expect(more?.content).toBe("world");
  const tail = await store.readCasTail("tc_tail", 5);
  expect(tail?.content).toBe("world");
  const item = store.transcript().find((row) => row.toolCallId === "tc_tail")!;
  expect(item.loadedTail).toBe(true);
  expect(item.outputText).toBe("…(已跳过前 6 字节)…\nworld");

  const source = "flowchart LR\nA-->B";
  const base = mermaidBaseKey(source, "ascii");
  const ascii60 = mermaidRenderKey(source, 60, "ascii");
  const first = store.renderMermaid(source, 60, "ascii");
  expect(first?.status).toBe("ready");
  expect(first?.lines?.join("\n")).toContain("A");
  expect(first?.lines?.join("\n")).toContain("B");
  expect(first?.svg).toBeNull();
  expect(store.mermaidBlocks()[ascii60].status).toBe("ready");
  expect(store.mermaidLatestReady()[base]).toBe(ascii60);

  const cached = store.renderMermaid(source, 60, "ascii");
  expect(cached?.status).toBe("ready");
  expect(cached).toBe(first);

  const ascii80 = mermaidRenderKey(source, 80, "ascii");
  const wider = store.renderMermaid(source, 80, "ascii");
  expect(wider?.status).toBe("ready");
  expect(store.mermaidBlocks()[ascii80].status).toBe("ready");
  expect(store.mermaidBlocks()[ascii60].status).toBe("ready");
  expect(store.mermaidLatestReady()[base]).toBe(ascii80);

  const svgKey = mermaidRenderKey(source, 60, "svg");
  const svg = store.renderMermaid(source, 60, "svg");
  expect(svg?.status).toBe("ready");
  expect(svg?.lines).toBeNull();
  expect(svg?.svg).toContain("<svg");
  expect(svg?.svg).toContain("--pele-");
  expect(store.mermaidBlocks()[svgKey].svg).toContain("<svg");
  expect(store.mermaidLatestReady()[mermaidBaseKey(source, "svg")]).toBe(svgKey);
  const svgWide = store.renderMermaid(source, 160, "svg");
  expect(svgWide?.status).toBe("ready");
  expect(mermaidRenderKey(source, 160, "svg")).toBe(svgKey);

  // ~keep 通道隔离、流式键与回退缓存：未闭合键独立于闭合键，解析失败均落在 fallback。
  const openKey = mermaidRenderKey(source, 60, "svg", true);
  expect(openKey).not.toBe(svgKey);
  const streamingSvg = store.renderMermaid(
    "flowchart LR\nA-->B\nC-->",
    60,
    "svg",
    true,
  );
  expect(streamingSvg?.status).toBe("ready");
  expect(streamingSvg?.svg).toContain("<svg");
  const openSvgKey = mermaidRenderKey("flowchart LR\nA-->B\nC-->", 60, "svg", true);
  expect(store.mermaidBlocks()[openSvgKey].status).toBe("ready");

  const asciiFallback = store.renderMermaid("NOT A DIAGRAM", 60, "ascii");
  expect(asciiFallback?.status).toBe("fallback");
  expect(asciiFallback?.lines).toBeNull();
  expect(asciiFallback?.svg).toBeNull();
  const fallbackAgain = store.renderMermaid("NOT A DIAGRAM", 60, "ascii");
  expect(fallbackAgain?.status).toBe("fallback");
  expect(fallbackAgain).toBe(asciiFallback);
  const svgFallback = store.renderMermaid("NOT A DIAGRAM", 60, "svg");
  expect(svgFallback?.status).toBe("fallback");
  expect(svgFallback?.svg).toBeNull();
  expect(svgFallback?.lines).toBeNull();
  const failed = store.renderMermaid("FAIL", 60, "ascii");
  expect(failed?.status).toBe("fallback");

  store.openLightbox("item_1:0", "cas://blake3", "图像预览");
  expect(store.lightbox()?.zoom).toBe(1);
  store.zoomLightbox(0.25);
  expect(store.lightbox()?.zoom).toBe(1.25);
  store.setLightboxZoom(5);
  expect(store.lightbox()?.zoom).toBe(2);
  store.setLightboxZoom(0.1);
  expect(store.lightbox()?.zoom).toBe(0.5);
  store.setLightboxZoom(1);
  store.closeLightbox();
  expect(store.lightbox()).toBeNull();
  store.dispose();
});

test("TopTabs 在 S3_Inspect 展开 1 行 Tabs，可切换子页并返回对话", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 4000 });
  expect(view.shows(byId(STREAM_FIXTURE_IDS.root))).toBe(true);
  expect(view.shows(byId(TOP_TABS_IDS.root))).toBe(true);
  expect(view.texts()).toContain("轨迹与变更");
  expect(view.texts()).toContain("载荷 JSON");
  expect(view.texts()).toContain("并排对比");
  expect(view.texts()).toContain("返回对话");
  await view.press(byId(TOP_TABS_IDS.tab("payloadViewer")));
  expect(view.accessibility(byId(TOP_TABS_IDS.tab("payloadViewer")))?.selected).toBe(true);
  await view.press(byId(TOP_TABS_IDS.tab("compare")));
  expect(view.accessibility(byId(TOP_TABS_IDS.tab("compare")))?.selected).toBe(true);
  await view.press(byId(TOP_TABS_IDS.back));
  expect(view.shows(byId(TOP_TABS_IDS.root))).toBe(false);
});

test("用户消息与媒体灯箱：无“你”、时间首行最右、长文折行、附件下置、外部来源与缺失时间", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 8000 });
  expect(view.shows(byId(STREAM_IDS.userRow("item_1")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.steerBadge("item_1")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.userTimestamp("item_1")))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.userTimestamp("item_1")))[0]).toMatch(/^\d{2}:\d{2}:\d{2}$/);
  expect(view.shows(byId(STREAM_IDS.userAttachments("item_1")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.attachmentThumb("item_1", 0)))).toBe(true);
  expect(view.texts().some((text) => text.includes("图像"))).toBe(true);
  expect(view.texts()).toContain("PDF");
  expect(view.texts()).toContain("音频");
  expect(view.texts()).toContain("视频");
  const thumbLayout = view.layout(byId(STREAM_IDS.attachmentImage("item_1", 0)));
  expect(thumbLayout?.width).toBe(32);
  expect(thumbLayout?.height).toBe(32);

  await view.press(byId(STREAM_IDS.attachmentThumb("item_1", 0)));
  expect(view.shows(byId(STREAM_IDS.lightbox))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.imageLightbox))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.lightboxZoomValue))).toContain("100%");
  await view.press(byId(STREAM_IDS.lightboxZoomIn));
  expect(view.texts(byId(STREAM_IDS.lightboxZoomValue))).toContain("125%");
  await view.press(byId(STREAM_IDS.lightboxZoomIn));
  expect(view.texts(byId(STREAM_IDS.lightboxZoomValue))).toContain("150%");
  await view.press(byId(STREAM_IDS.lightboxZoomOut));
  expect(view.texts(byId(STREAM_IDS.lightboxZoomValue))).toContain("125%");
  await view.press(byId(STREAM_IDS.lightboxZoomReset));
  expect(view.texts(byId(STREAM_IDS.lightboxZoomValue))).toContain("100%");
  await view.keyboard.press("escape");
  expect(view.shows(byId(STREAM_IDS.imageLightbox))).toBe(false);

  expect(view.texts().some((text) => text.includes("第 12 行粘贴内容"))).toBe(false);
  await view.press(byId(STREAM_IDS.pasteTrigger("item_2")));
  expect(view.texts().some((text) => text.includes("第 12 行粘贴内容"))).toBe(true);
  await view.press(byId(STREAM_IDS.pasteTrigger("item_2")));
  expect(view.texts().some((text) => text.includes("第 12 行粘贴内容"))).toBe(false);

  // ~keep 用户行统一去掉「你」；短消息与时间同一首行，时间右边界贴齐正文列右侧。
  const continueId = STREAM_FIXTURE_ITEM_IDS.continueUser;
  expect(view.shows(byId(STREAM_IDS.userText(continueId)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.userRow(continueId)))).not.toContain("你");
  const shortText = view.layout(byId(STREAM_IDS.userText(continueId)));
  const shortTime = view.layout(byId(STREAM_IDS.userTimestamp(continueId)));
  expect(shortText).not.toBeNull();
  expect(shortTime).not.toBeNull();
  expect(shortTime!.x).toBeGreaterThan(shortText!.x);
  expect(Math.abs(shortTime!.y - shortText!.y)).toBeLessThanOrEqual(2);
  const row = view.layout(byId(STREAM_IDS.userRow(continueId)));
  expect(row).not.toBeNull();
  const rightEdge = shortTime!.x + shortTime!.width;
  expect(rightEdge).toBeGreaterThan(row!.x + row!.width * 0.75);

  // ~keep 长文本在弹性内容列内折行，时间 shrink-0 固定首行最右，不随正文宽度漂移。
  const longId = STREAM_FIXTURE_ITEM_IDS.longTextUser;
  expect(view.texts(byId(STREAM_IDS.userRow(longId)))).not.toContain("你");
  const longText = view.layout(byId(STREAM_IDS.userText(longId)));
  const longTime = view.layout(byId(STREAM_IDS.userTimestamp(longId)));
  expect(longText).not.toBeNull();
  expect(longTime).not.toBeNull();
  expect(longText!.height).toBeGreaterThan(shortText!.height);
  expect(Math.abs(longTime!.y - longText!.y)).toBeLessThanOrEqual(2);
  expect(longTime!.x).toBeGreaterThan(longText!.x);
  expect(Math.abs(longTime!.x + longTime!.width - rightEdge)).toBeLessThanOrEqual(1);

  // ~keep 附件位于正文行下方并与内容列左对齐，时间仍对齐首行右侧。
  const attachmentId = STREAM_FIXTURE_ITEM_IDS.attachmentUser;
  expect(view.texts(byId(STREAM_IDS.userRow(attachmentId)))).not.toContain("你");
  const attachmentText = view.layout(byId(STREAM_IDS.userText(attachmentId)));
  const attachmentTime = view.layout(byId(STREAM_IDS.userTimestamp(attachmentId)));
  const attachmentBox = view.layout(byId(STREAM_IDS.userAttachments(attachmentId)));
  expect(attachmentText).not.toBeNull();
  expect(attachmentTime).not.toBeNull();
  expect(attachmentBox).not.toBeNull();
  expect(Math.abs(attachmentText!.x - attachmentBox!.x)).toBeLessThanOrEqual(2);
  expect(attachmentBox!.y).toBeGreaterThan(attachmentText!.y);
  expect(Math.abs(attachmentTime!.y - attachmentText!.y)).toBeLessThanOrEqual(2);
  expect(
    Math.abs(attachmentTime!.x + attachmentTime!.width - rightEdge),
  ).toBeLessThanOrEqual(1);

  // ~keep 外部注入保留来源文字与 skill 语义色，仍无「你」且时间首行最右。
  const externalId = STREAM_FIXTURE_ITEM_IDS.externalUser;
  expect(view.texts(byId(STREAM_IDS.userRow(externalId))).join("|")).toContain(
    "plugin:observer · 外部注入",
  );
  expect(view.texts(byId(STREAM_IDS.userRow(externalId))).join("|")).not.toContain("你");
  expect(view.texts(byId(STREAM_IDS.userRow(externalId))).join("|")).toContain(
    "插件注入的外部消息",
  );
  const externalTime = view.layout(byId(STREAM_IDS.userTimestamp(externalId)));
  expect(externalTime).not.toBeNull();
  expect(Math.abs(externalTime!.x + externalTime!.width - rightEdge)).toBeLessThanOrEqual(1);

  // ~keep 时间戳缺失时只渲染内容，不保留占位空白。
  const missingTimeId = STREAM_FIXTURE_ITEM_IDS.missingTimeUser;
  expect(view.shows(byId(STREAM_IDS.userRow(missingTimeId)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.userTimestamp(missingTimeId)))).toBe(false);
  expect(view.texts(byId(STREAM_IDS.userRow(missingTimeId))).join("|")).toContain(
    "无时间戳的用户消息",
  );
  expect(view.shows(byId(STREAM_IDS.userRow("item_1")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.userTimestamp("item_1")))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.userRow("item_1")))).not.toContain("你");
});

test("助手与系统模块：思考两态均可展开、Mermaid 有序原位与逐块渲染、源码切换、截断尾标与系统微行", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 8000 });
  const sourceA = "flowchart LR\n  A --> B";
  const keyA = mermaidUiKey(sourceA, 0);
  const keyFail = mermaidUiKey("FAIL", 1);
  await view.waitUntil(
    () =>
      view.shows(byId(STREAM_IDS.mermaidAscii(keyA))) ||
      view.shows(byId(STREAM_IDS.mermaidSvg(keyA))),
  );
  const isTerminal = view.shows(byId(STREAM_IDS.mermaidAscii(keyA)));
  const readyTitle = isTerminal ? "mermaid · lovely-mermaid Unicode/CJK" : "mermaid · pele 矢量图";
  const renderedId = (key: string) =>
    STREAM_IDS[isTerminal ? "mermaidAscii" : "mermaidSvg"](key);
  expect(view.texts()).toContain("claude-sonnet-4");
  expect(view.texts().some((text) => text.includes("effort:"))).toBe(false);
  expect(view.texts()).not.toContain("检查宽度与回退策略");
  expect(view.texts()).toContain("已思考");
  expect(view.texts()).toContain("思考中");
  await view.press(byId(STREAM_IDS.reasoningTrigger("item_3")));
  expect(view.texts()).toContain("检查宽度与回退策略");
  await view.press(byId(STREAM_IDS.reasoningTrigger("item_3")));
  expect(view.texts()).not.toContain("检查宽度与回退策略");
  expect(view.texts()).toContain("tool · 2.5s");

  // ~keep live「思考中」可展开查看进行中的推理内容
  expect(view.texts()).not.toContain("正在核对窄屏 64 列布局边界");
  await view.press(byId(STREAM_IDS.reasoningLiveTrigger("stream:live")));
  expect(view.texts()).toContain("正在核对窄屏 64 列布局边界");
  await view.press(byId(STREAM_IDS.reasoningLiveTrigger("stream:live")));
  expect(view.texts()).not.toContain("正在核对窄屏 64 列布局边界");

  // ~keep 单一有序分段：原文/图/中间正文/图/尾部按顺序原位呈现，不把全部图堆到消息末尾。
  expect(view.shows(byId(STREAM_IDS.assistantMarkdown("item_3", 0)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.assistantMarkdown("item_3", 2)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.assistantMarkdown("item_3", 4)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.assistantMarkdown("item_3", 2))).join("")).toContain("中间正文");
  const order = [
    STREAM_IDS.assistantMarkdown("item_3", 0),
    STREAM_IDS.mermaid(keyA),
    STREAM_IDS.assistantMarkdown("item_3", 2),
    STREAM_IDS.mermaid(keyFail),
    STREAM_IDS.assistantMarkdown("item_3", 4),
  ];
  const positions = order.map((testID) => view.layout(byId(testID))?.y ?? -1);
  for (let index = 0; index < positions.length; index += 1) {
    expect(positions[index]).toBeGreaterThanOrEqual(0);
    if (index > 0) expect(positions[index]).toBeGreaterThan(positions[index - 1]);
  }

  // ~keep 已闭合块 ready 后自动展开真实结果；GUI 使用 SVG，TUI 使用按列宽渲染的 ASCII。
  expect(view.texts(byId(STREAM_IDS.mermaid(keyA))).join("|")).toContain(readyTitle);
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyA)))?.expanded).toBe(true);
  expect(view.shows(byId(renderedId(keyA)))).toBe(true);
  expect(
    view.shows(byId(STREAM_IDS[isTerminal ? "mermaidSvg" : "mermaidAscii"](keyA))),
  ).toBe(false);
  if (isTerminal) {
    expect(view.texts(byId(STREAM_IDS.mermaidAscii(keyA))).join("\n")).toContain("A");
    expect(view.texts(byId(STREAM_IDS.mermaidAscii(keyA))).join("\n")).toContain("B");
  }
  expect(view.shows(byId(STREAM_IDS.mermaidToggle(keyA)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyA)))).toBe(false);

  // ~keep 源码切换独立于块展开态：切源码 → 收起 → 再展开仍保持源码视图 → 切回渲染。
  await view.press(byId(STREAM_IDS.mermaidToggle(keyA)));
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyA)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaidSource(keyA))).join("\n")).toContain(sourceA);
  expect(view.shows(byId(renderedId(keyA)))).toBe(false);
  await view.press(byId(STREAM_IDS.mermaidTrigger(keyA)));
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyA)))?.expanded).toBe(false);
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyA)))).toBe(false);
  await view.press(byId(STREAM_IDS.mermaidTrigger(keyA)));
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyA)))?.expanded).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyA)))).toBe(true);
  await view.press(byId(STREAM_IDS.mermaidToggle(keyA)));
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyA)))).toBe(false);
  expect(view.shows(byId(renderedId(keyA)))).toBe(true);
  expect(view.texts().some((text) => text.includes("A --> B"))).toBe(false);

  // ~keep 解析失败原位回退源码，不显示示例或假图。
  expect(view.shows(byId(STREAM_IDS.mermaid(keyFail)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaid(keyFail))).join("|")).toContain("mermaid · 源码回退");
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyFail)))?.expanded).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidFallback(keyFail)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaidFallback(keyFail))).join("")).toContain(
    "mermaid · 源码回退 · 解析失败或超出可用宽度",
  );
  expect(view.count(byId(STREAM_IDS.mermaidStatusIcon(keyFail)))).toBe(1);
  expect(view.texts(byId(STREAM_IDS.mermaidSource(keyFail))).join("\n")).toContain("FAIL");
  expect(view.shows(byId(STREAM_IDS.mermaidToggle(keyFail)))).toBe(false);

  // ~keep 同一消息后续未闭合围栏不影响前面已闭合图；未闭合块单行生成中并可流式预览，切源码展示原始源码。
  const unclosedId = STREAM_FIXTURE_ITEM_IDS.unclosedAssistant;
  const closedRS = "flowchart LR\n  R --> S";
  const keyRS = mermaidUiKey(closedRS, 0);
  const keyOpen = mermaidOpenKey(unclosedId, 1);
  const openRenderedId = STREAM_IDS[isTerminal ? "mermaidAscii" : "mermaidSvg"](keyOpen);
  expect(view.shows(byId(STREAM_IDS.mermaid(keyRS)))).toBe(true);
  expect(view.shows(byId(renderedId(keyRS)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaid(keyOpen)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaid(keyOpen))).join("|")).toContain("mermaid · 生成中");
  await view.waitUntil(() => view.shows(byId(openRenderedId)));
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyOpen)))?.expanded).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyOpen)))).toBe(false);
  expect(view.shows(byId(STREAM_IDS.mermaidToggle(keyOpen)))).toBe(true);
  expect(view.texts().some((text) => text.includes("P --> Q"))).toBe(false);
  await view.press(byId(STREAM_IDS.mermaidToggle(keyOpen)));
  expect(view.shows(byId(STREAM_IDS.mermaidSource(keyOpen)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaidSource(keyOpen))).join("\n")).toContain(
    "flowchart TD\n  P --> Q",
  );
  await view.press(byId(STREAM_IDS.mermaidToggle(keyOpen)));
  expect(view.shows(byId(openRenderedId))).toBe(true);
  await view.press(byId(STREAM_IDS.mermaidTrigger(keyOpen)));
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyOpen)))?.expanded).toBe(false);
  await view.press(byId(STREAM_IDS.mermaidTrigger(keyOpen)));
  expect(view.accessibility(byId(STREAM_IDS.mermaidTrigger(keyOpen)))?.expanded).toBe(true);

  expect(view.shows(byId(STREAM_IDS.truncationTail("item_3")))).toBe(true);
  expect(view.texts()).toContain("输出已达上限，回复可能不完整");
  expect(view.shows(byId(STREAM_IDS.continueGeneration("item_3")))).toBe(true);

  expect(view.texts()).not.toContain("完成流式展示层");
  const internalEpochTerm = ["纪", "元"].join("");
  expect(view.texts().some((text) => text.includes(internalEpochTerm))).toBe(false);
  expect(view.texts().some((text) => text.includes("晶脉节点"))).toBe(false);
  await view.press("label:上下文已压缩");
  expect(view.texts()).toContain("目标 完成流式展示层");
  expect(view.texts().some((text) => text.includes(internalEpochTerm))).toBe(false);
  expect(view.texts().some((text) => text.includes("晶脉节点"))).toBe(false);
  expect(view.texts()).toContain("待确认：窄屏 64 列如何处理?");
  // ~keep 对话流由真实事实驱动：活动上下文摘要经 Inspect 等入口查看
  expect(view.texts().some((text) => text.includes("上下文摘要 · seq"))).toBe(false);

  expect(view.texts().some((text) => text.includes("已回退项目文件至检查点 cp_4"))).toBe(true);
  expect(view.texts().some((text) => text.includes("已完成 · 3 步"))).toBe(true);
  expect(view.texts().some((text) => text.includes("已收口"))).toBe(true);
  expect(view.texts().some((text) => text.includes("轮次已取消"))).toBe(true);
  expect(view.texts().some((text) => text.includes("模型调用失败"))).toBe(true);
  expect(view.texts()).toContain("重试本步");
});

test("Mermaid 本地双引擎：CJK/mindmap/pie、流式切片、超宽回退与明暗主题注入", () => {
  const flowchart = renderMermaidRaw("flowchart LR\n A[开始] --> B[结束]", 120, "ascii");
  expect(flowchart.lines?.join("\n")).toContain("开始");
  expect(flowchart.lines?.join("\n")).toContain("结束");
  const sequence = renderMermaidRaw(
    "sequenceDiagram\n Alice->>Bob: 你好\n Bob-->>Alice: 收到",
    120,
    "ascii",
  );
  expect(sequence.lines?.join("\n")).toContain("你好");
  const mindmap = renderMermaidRaw(
    "mindmap\n  root((中心))\n    分支一\n    分支二",
    120,
    "ascii",
  );
  expect(mindmap.lines?.join("\n")).toContain("分支一");
  const pie = renderMermaidRaw('pie title 占比\n "甲" : 60\n "乙" : 40', 120, "ascii");
  expect(pie.lines?.join("\n")).toContain("甲");

  const svgFlow = renderMermaidRaw("flowchart LR\n A[开始] --> B[结束]", 120, "svg");
  expect(svgFlow.svg).toContain("<svg");
  expect(svgFlow.svg).toContain("开始");
  for (const source of [
    "sequenceDiagram\n Alice->>Bob: 你好",
    "mindmap\n  root((中心))\n    分支一",
    'pie title 占比\n "甲" : 60',
  ]) {
    const rendered = renderMermaidRaw(source, 120, "svg");
    expect(rendered.svg).toContain("<svg");
  }

  // ~keep 未闭合围栏：TUI 保留流式前缀渲染；Web 先裁去末尾不完整行再交给 pele。
  const partial = "flowchart TD\n  A[开始] --> B[结束]\n  B --> C[";
  expect(renderMermaidRaw(partial, 120, "ascii", true).lines?.join("\n")).toContain("开始");
  expect(sliceMermaidStreamSource(partial, "svg", true)).toBe(
    "flowchart TD\n  A[开始] --> B[结束]",
  );
  expect(sliceMermaidStreamSource(partial, "svg", false)).toBe(partial);
  expect(renderMermaidRaw(partial, 120, "svg", true).svg).toContain("<svg");

  // ~keep 超宽与非法源码返回空走单行单图标源码回退。
  expect(
    renderMermaidRaw("flowchart LR\n  很宽的节点名称 --> 另一侧很宽的节点名称", 8, "ascii")
      .lines,
  ).toBeNull();
  expect(renderMermaidRaw("NOT A DIAGRAM", 80, "ascii").lines).toBeNull();
  expect(renderMermaidRaw("NOT A DIAGRAM", 80, "svg").svg).toBeNull();

  // ~keep 主题变量内联注入根 <svg style>，light/dark 值可区分且不依赖页面 CSS 继承。
  const svg = svgFlow.svg!;
  const light = injectPeleTheme(svg, "--pele-bg:#F4F2ED;--pele-fg:#1F2B37;");
  const dark = injectPeleTheme(svg, "--pele-bg:#121821;--pele-fg:#ECE8E1;");
  expect(light).toContain(' style="--pele-bg:#F4F2ED;--pele-fg:#1F2B37;');
  expect(dark).toContain(' style="--pele-bg:#121821;--pele-fg:#ECE8E1;');
  expect(light).not.toBe(dark);
  const vars = peleThemeVars();
  expect(vars).toContain("--pele-bg:");
  expect(vars).toContain("--pele-fg:");
  expect(vars).toContain("--pele-series-8:");
});

test("Mermaid 宽度、流式节流防抖与明暗主题联动：TUI 按列宽重算、GUI SVG 免重算、峰值只增不减闭合收敛", async () => {
  const view = await open("./__tests__/MermaidWidthFixture.tsx", {
    width: 1280,
    height: 900,
  });
  const platformText = view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.platform)).join("");
  const isTerminal = platformText.includes("terminal");
  const uiKey = MERMAID_WIDTH_FIXTURE_UI_KEY;
  const trigger = STREAM_IDS.mermaidTrigger(uiKey);
  const asciiId = STREAM_IDS.mermaidAscii(uiKey);
  const svgId = STREAM_IDS.mermaidSvg(uiKey);
  const renderedId = isTerminal ? asciiId : svgId;
  const readyTitle = isTerminal ? "mermaid · lovely-mermaid Unicode/CJK" : "mermaid · pele 矢量图";
  const callsText = () => view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.calls)).join("");
  const blockCount = () => Number(/blocks:(\d+)/.exec(callsText())?.[1] ?? 0);
  const mermaidText = () => view.texts(byId(STREAM_IDS.mermaid(uiKey))).join("|");

  // ~keep 闭合图本地同步渲染 ready 后自动展开真实结果（不是假图/示例）。
  await view.waitUntil(() => view.shows(byId(renderedId)));
  expect(mermaidText()).toContain(readyTitle);
  expect(view.accessibility(byId(trigger))?.expanded).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidToggle(uiKey)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaidSource(uiKey)))).toBe(false);

  const blocksBeforeResize = blockCount();
  await view.press(byId(MERMAID_WIDTH_FIXTURE_IDS.resize));
  if (isTerminal) {
    // ~keep TUI 宽度重算生成新键并保持折叠覆盖态不跳动。
    await view.waitUntil(() => blockCount() > blocksBeforeResize);
    expect(view.shows(byId(asciiId))).toBe(true);
    expect(mermaidText()).toContain(readyTitle);
    expect(view.accessibility(byId(trigger))?.expanded).toBe(true);
    await view.press(byId(trigger));
    expect(view.shows(byId(asciiId))).toBe(false);
    await view.press(byId(trigger));
    expect(view.accessibility(byId(trigger))?.expanded).toBe(true);
  } else {
    // ~keep GUI SVG 通道键不含宽度：视口列宽变化不新增缓存键，正常显示就绪图。
    expect(blockCount()).toBe(blocksBeforeResize);
    expect(view.shows(byId(svgId))).toBe(true);
    expect(mermaidText()).toContain(readyTitle);
    expect(view.accessibility(byId(trigger))?.expanded).toBe(true);
  }

  // ~keep 未闭合围栏流式预览：标题保持生成中，追加 token 后高度只增不减，闭合后收敛到精确 ready 高度。
  const streamKey = MERMAID_STREAM_FIXTURE_UI_KEY;
  const streamRendered = (key: string) =>
    STREAM_IDS[isTerminal ? "mermaidAscii" : "mermaidSvg"](key);
  await view.waitUntil(() => view.shows(byId(streamRendered(streamKey))));
  expect(view.texts(byId(STREAM_IDS.mermaid(streamKey))).join("|")).toContain(
    "mermaid · 生成中",
  );
  let previousHeight = view.layout(byId(STREAM_IDS.mermaid(streamKey)))?.height ?? 0;
  expect(previousHeight).toBeGreaterThan(0);
  const appended: string[] = [];
  for (const chunk of ["\n  C --> D[收尾]", "\n  D --> E[汇总]"]) {
    await view.press(byId(MERMAID_WIDTH_FIXTURE_IDS.release));
    appended.push(chunk);
    await new Promise<void>((resolve) => setTimeout(resolve, 150));
    await view.waitUntil(() => view.shows(byId(streamRendered(streamKey))));
    const nextHeight = view.layout(byId(STREAM_IDS.mermaid(streamKey)))?.height ?? 0;
    expect(nextHeight).toBeGreaterThanOrEqual(previousHeight);
    previousHeight = nextHeight;
  }
  const finalSource = `${MERMAID_STREAM_FIXTURE_SOURCE}${appended.join("")}`;
  const finalKey = mermaidUiKey(finalSource, 0);
  await view.press(byId(MERMAID_WIDTH_FIXTURE_IDS.close));
  await view.waitUntil(() => view.shows(byId(STREAM_IDS.mermaid(finalKey))));
  await view.waitUntil(() =>
    view.texts(byId(STREAM_IDS.mermaid(finalKey))).join("|").includes(readyTitle),
  );
  expect(view.shows(byId(streamRendered(finalKey)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.mermaid(finalKey))).join("|")).not.toContain("生成中");
  await view.press(byId(STREAM_IDS.mermaidToggle(finalKey)));
  expect(view.texts(byId(STREAM_IDS.mermaidSource(finalKey))).join("\n")).toContain(
    "收尾",
  );
  await view.press(byId(STREAM_IDS.mermaidToggle(finalKey)));

  // ~keep 明暗主题联动：切换主题后 --pele-* 内联变量随之变化。
  const varsBefore = view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.themeVars)).join("");
  expect(varsBefore).toContain("--pele-bg:");
  const platformBefore = view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.platform)).join("");
  await view.press(byId(MERMAID_WIDTH_FIXTURE_IDS.theme));
  await view.waitUntil(
    () => view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.platform)).join("") !== platformBefore,
  );
  const varsAfter = view.texts(byId(MERMAID_WIDTH_FIXTURE_IDS.themeVars)).join("");
  expect(varsAfter).toContain("--pele-bg:");
  expect(varsAfter).not.toBe(varsBefore);
});

test("工具/执行模块：只读活动组、MCP、DiffView classic、write 预览、bash 分流、Aborted、run_code 三段与 CAS 尾读", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1600, height: 5000 });
  expect(view.texts().some((text) => text.includes("探索了 3 项"))).toBe(true);
  await view.press("label:只读活动组");
  expect(view.texts()).toContain("read");
  expect(view.texts().some((text) => text.includes("mcp:context7.query_docs"))).toBe(true);

  expect(view.shows(byId(STREAM_IDS.diffView("tool:tc_edit")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.writePreview("tool:tc_write")))).toBe(false);
  await view.press(byId(STREAM_IDS.diffTrigger("tool:tc_write")));
  expect(view.shows(byId(STREAM_IDS.writePreview("tool:tc_write")))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.writePreview("tool:tc_write")))[0]).toMatch(/1 \| 第一行/);

  // ~keep 完成事实会清空流式 chunks，完成态统一落入静态输出分支。
  expect(view.shows(byId(STREAM_IDS.execStdout("tool:tc_bash", 0)))).toBe(false);
  expect(view.shows(byId(STREAM_IDS.execOutput("tool:tc_bash")))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.execOutput("tool:tc_bash"))).join("")).toContain("ok");
  expect(view.texts(byId(STREAM_IDS.execOutput("tool:tc_bash"))).join("")).toContain("warn");
  expect(view.texts().some((text) => text.includes("已中止"))).toBe(true);
  expect(view.texts().some((text) => text.includes("崩溃恢复状态待人工确认"))).toBe(true);

  expect(view.shows(byId(STREAM_IDS.runCodeSource("tool:tc_rc")))).toBe(false);
  await view.press(byId(STREAM_IDS.runCodeScriptTrigger("tool:tc_rc")));
  expect(view.shows(byId(STREAM_IDS.runCodeSource("tool:tc_rc")))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.runCodeSource("tool:tc_rc")))[0]).toContain("const x = 1;");
  expect(view.texts().some((text) => text.includes("grep"))).toBe(true);
  expect(view.texts().some((text) => text.includes("return: 1"))).toBe(true);

  expect(view.shows(byId(STREAM_IDS.execCas("tool:tc_cas")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.execCasTail("tool:tc_cas")))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.execCasMore("tool:tc_cas")))).toBe(true);
  await view.press(byId(STREAM_IDS.execCasTail("tool:tc_cas")));
  expect(view.texts().some((text) => text.includes("TAIL_MARKER"))).toBe(true);
});

test("大输出渲染：流式 chunk 与静态输出分支共用预览字符/行数上限", async () => {
  const view = await open("./__tests__/LargeOutputStreamFixture.tsx", {
    width: 1280,
    height: 1600,
  });
  expect(view.shows(byId(LARGE_OUTPUT_FIXTURE_IDS.root))).toBe(true);
  const chunkText = view.texts(byId(STREAM_IDS.execStdout("tool:tc_large", 0))).join("");
  expect(chunkText).toContain("chunk-100999");
  expect(chunkText.length <= TOOL_PREVIEW_MAX_CHARS).toBe(true);
  expect(chunkText.split("\n").length <= TOOL_PREVIEW_MAX_LINES).toBe(true);
  view.dispose();

  const staticView = await open("./__tests__/LargeStaticOutputFixture.tsx", {
    width: 1280,
    height: 1600,
  });
  expect(staticView.shows(byId(LARGE_STATIC_OUTPUT_FIXTURE_IDS.root))).toBe(true);
  await staticView.press(byId(STREAM_IDS.execTrigger("tool:tc_static")));
  await staticView.waitUntil(() =>
    staticView.shows(byId(STREAM_IDS.execOutput("tool:tc_static"))),
  );
  const staticText = staticView
    .texts(byId(STREAM_IDS.execOutput("tool:tc_static")))
    .join("");
  expect(staticText).toContain("static-100999");
  expect(staticText.length <= TOOL_PREVIEW_MAX_CHARS).toBe(true);
  expect(staticText.split("\n").length <= TOOL_PREVIEW_MAX_LINES).toBe(true);
  staticView.dispose();
});

test("CAS 尾读展示不被初始预览反向截断且 run_code 返回值限制在 200 行内", async () => {
  const view = await open("./__tests__/ExecBoundsFixture.tsx", {
    width: 1280,
    height: 2400,
  });
  expect(view.shows(byId(EXEC_BOUNDS_FIXTURE_IDS.root))).toBe(true);
  await view.press(byId(STREAM_IDS.execCasTail("tool:tc_cas_bounds")));
  await view.waitUntil(() =>
    view
      .texts(byId(STREAM_IDS.execOutput("tool:tc_cas_bounds")))
      .join("")
      .includes("TAIL_BOUNDS_MARKER"),
  );
  const casText = view.texts(byId(STREAM_IDS.execOutput("tool:tc_cas_bounds"))).join("");
  expect(casText).toContain("已跳过前");
  expect(casText.length).toBeGreaterThan(TOOL_PREVIEW_MAX_CHARS);
  expect(casText).toContain("TAIL_BOUNDS_MARKER");

  const rcText = view.texts(byId(STREAM_IDS.runCodeOutput("tool:tc_rc_bounds"))).join("");
  expect(rcText).toContain("rc-line-499");
  expect(rcText.split("\n").length).toBeLessThanOrEqual(TOOL_PREVIEW_MAX_LINES);
  view.dispose();
});

test("Mermaid 主题注入转义与作用域：不展开文本节点、支持嵌套括号 fallback 且 open 帧不污染 latest", () => {
  const svg =
    '<svg viewBox="0 0 10 10"><style>rect{fill:var(--pele-bg);stroke:var(--missing, rgb(1, 2, 3))}</style><rect fill="var(--pele-bg)" stroke="var(--missing, rgb(4, 5, 6))"/><text>var(--pele-bg) var(--missing, rgb(7, 8, 9))</text></svg>';
  const themed = injectPeleTheme(svg, '--pele-bg:#F4F2ED;--bad:"><x>&;');
  expect(themed).toContain("--bad:&quot;&gt;&lt;x&gt;&amp;;");
  expect(themed).toContain("fill:#F4F2ED");
  expect(themed).toContain("stroke:rgb(1, 2, 3)");
  expect(themed).toContain('fill="#F4F2ED"');
  expect(themed).toContain('stroke="rgb(4, 5, 6)"');
  expect(themed).toContain("<text>var(--pele-bg) var(--missing, rgb(7, 8, 9))</text>");

  const store = createAppStore(new MemoryMockTransport());
  const source = "flowchart LR\n  A-->B";
  const closed = store.renderMermaid(source, 120, "svg", false);
  expect(closed?.status).toBe("ready");
  const closedBase = mermaidBaseKey(source, "svg", false);
  const before = { ...store.mermaidLatestReady() };
  expect(before[closedBase]).toBe(mermaidRenderKey(source, 120, "svg", false));
  store.renderMermaid(source, 120, "svg", true);
  expect(store.mermaidLatestReady()).toEqual(before);
  expect(
    Object.prototype.hasOwnProperty.call(
      store.mermaidLatestReady(),
      mermaidBaseKey(source, "svg", true),
    ),
  ).toBe(false);

  let lastSource = source;
  for (let index = 0; index < MERMAID_CACHE_LIMIT + 8; index += 1) {
    lastSource = `flowchart LR\n  A${index}-->B${index}`;
    expect(store.renderMermaid(lastSource, 120, "svg", false)?.status).toBe("ready");
  }
  expect(Object.keys(store.mermaidLatestReady()).length).toBe(MERMAID_CACHE_LIMIT);
  expect(store.mermaidLatestReady()[mermaidBaseKey(lastSource, "svg", false)]).toBeTruthy();
  store.dispose();
});

test("脱底后显示非抢焦回到最新胶囊，点击后恢复粘底并清除未读", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 900 });
  expect(view.shows(byId(TRANSCRIPT_IDS.root))).toBe(true);
  expect(view.shows(byId(TRANSCRIPT_IDS.jumpToBottom))).toBe(true);
  expect(view.texts()).toContain("1 条新动态");
  await view.press(byId(TRANSCRIPT_IDS.jumpToBottom));
  expect(view.shows(byId(TRANSCRIPT_IDS.jumpToBottom))).toBe(false);
});
