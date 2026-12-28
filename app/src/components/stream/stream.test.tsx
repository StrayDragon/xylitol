// ~keep
// 流模块单测：ToolRenderer 分发、滚动状态机、CAS 尾读续读、Mermaid 渲染缓存、灯箱缩放与 6 原子模块 UI 闭环。

import { platform } from "nsh";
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
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { FactEnvelope, FactPayload } from "../../protocol";
import {
  extractMermaidBlocks,
  stripMermaidBlocks,
  hasUnclosedFence,
  pendingMermaidFence,
} from "./AssistantAndMermaidRow";
import { formatBytes, formatElapsed, modalityOf } from "./helpers";
import { byId } from "../../ui";
import { TOP_TABS_IDS } from "../TopTabs";
import { TRANSCRIPT_IDS } from "../Transcript";
import { STREAM_IDS } from "./ids";
import { STREAM_FIXTURE_IDS } from "./__tests__/StreamFixture";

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

class StreamTestTransport extends MemoryMockTransport {
  async renderMermaid(
    source: string,
    _width: number,
  ): Promise<{ lines: string[] | null; svg?: string | null } | null> {
    if (source.includes("FAIL")) return null;
    if (source.includes("SVG")) {
      return { lines: null, svg: "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>" };
    }
    return { lines: ["[A]──▶[B]"], svg: null };
  }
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

test("Mermaid 围栏提取/剥离与 4 模态/字节/耗时展示辅助", () => {
  const itemId = "item_1";
  const source = [
    "正文",
    "```mermaid",
    "flowchart LR",
    "  A --> B",
    "```",
    "中间",
    "```mermaid",
    "FAIL",
    "```",
  ].join("\n");
  const blocks = extractMermaidBlocks(itemId, source);
  expect(blocks).toHaveLength(2);
  expect(blocks[0].id).toBe("item_1:mermaid:0");
  expect(blocks[0].source).toContain("flowchart LR");
  expect(blocks[1].source).toBe("FAIL");
  const body = stripMermaidBlocks(source);
  expect(body).not.toContain("flowchart LR");
  expect(body).toContain("正文");
  expect(body).toContain("中间");

  // ~keep 封口门控：存在未闭合围栏时不产出任何可渲染块，等待封口态给出围栏前正文与未封口源码。
  const halfClosed = ["正文", "```mermaid", "flowchart LR", "  A --> B"].join("\n");
  expect(hasUnclosedFence(halfClosed)).toBe(true);
  expect(extractMermaidBlocks("item_h", halfClosed)).toHaveLength(0);
  const pendingFence = pendingMermaidFence(halfClosed);
  expect(pendingFence?.before).toContain("正文");
  expect(pendingFence?.body).toContain("```mermaid");
  expect(pendingFence?.body).toContain("A --> B");
  expect(hasUnclosedFence(source)).toBe(false);
  expect(pendingMermaidFence(source)).toBeNull();

  const nested = [
    "````markdown",
    "```mermaid",
    "flowchart LR",
    "A --> B",
    "```",
    "````",
  ].join("\n");
  expect(hasUnclosedFence(nested)).toBe(false);
  expect(extractMermaidBlocks("item_nested", nested)).toHaveLength(0);
  expect(stripMermaidBlocks(nested)).toContain("```mermaid");

  expect(modalityOf("image/png")).toBe("image");
  expect(modalityOf("application/pdf")).toBe("pdf");
  expect(modalityOf("audio/mp4")).toBe("audio");
  expect(modalityOf("video/mp4")).toBe("video");
  expect(modalityOf("text/plain")).toBe("file");
  expect(formatBytes(184 * 1024)).toBe("184.0 KiB");
  expect(formatElapsed(2500)).toBe("2.5s");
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

test("store CAS 尾读/续读、Mermaid 渲染缓存与灯箱缩放", async () => {
  const transport = new StreamTestTransport();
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

  const lines = await store.renderMermaid("flowchart LR\nA-->B", 60, "diagram-1");
  expect(lines).toEqual(["[A]──▶[B]"]);
  expect(store.mermaidBlocks()["diagram-1"].status).toBe("ready");
  const fallback = await store.renderMermaid("FAIL", 60, "diagram-2");
  expect(fallback).toBeNull();
  expect(store.mermaidBlocks()["diagram-2"].status).toBe("fallback");
  const svg = await store.renderMermaid("SVG flow", 60, "diagram-svg");
  expect(svg).toBeNull();
  expect(store.mermaidBlocks()["diagram-svg"].status).toBe("ready");
  expect(store.mermaidBlocks()["diagram-svg"].svg).toContain("<svg");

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

test("用户消息与媒体灯箱：时间戳、插队、4 模态芯片、32x32 缩略图、长粘贴折叠", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 4000 });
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
});

test("助手与系统模块：思考两态均可展开、Mermaid 封口门控与源码切换、截断尾标、去抽象化上下文与系统微行", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 4000 });
  expect(view.texts()).toContain("claude-sonnet-4");
  expect(view.texts()).not.toContain("检查宽度与回退策略");
  expect(view.texts()).toContain("已思考");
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

  if (platform.idiom === "terminal") {
    expect(view.shows(byId(STREAM_IDS.mermaid("item_3:mermaid:0")))).toBe(true);
    expect(view.texts(byId(STREAM_IDS.mermaidAscii("item_3:mermaid:0")))).toContain("[A]──▶[B]");
    expect(view.shows(byId(STREAM_IDS.mermaidFallback("item_3:mermaid:1")))).toBe(true);
    expect(view.texts()).toContain("解析失败或超出可用宽度");
  } else {
    expect(view.shows(byId(STREAM_IDS.assistantMarkdown("item_3")))).toBe(true);
    expect(view.shows(byId(STREAM_IDS.mermaid("item_3:mermaid:0")))).toBe(true);
    expect(view.texts(byId(STREAM_IDS.mermaidAscii("item_3:mermaid:0")))).toContain("[A]──▶[B]");
    expect(view.shows(byId(STREAM_IDS.mermaidFallback("item_3:mermaid:1")))).toBe(true);
  }

  // ~keep 默认渲染态，点击切源码后再切回渲染
  expect(view.texts().some((text) => text.includes("A --> B"))).toBe(false);
  await view.press(byId(STREAM_IDS.mermaidToggle("item_3:mermaid:0")));
  expect(view.texts(byId(STREAM_IDS.mermaidSource("item_3:mermaid:0")))[0]).toContain("flowchart LR");
  await view.press(byId(STREAM_IDS.mermaidToggle("item_3:mermaid:0")));
  expect(view.texts().some((text) => text.includes("A --> B"))).toBe(false);

  // ~keep 未封口围栏整条消息不渲染 Mermaid，显示等待封口态与源码
  expect(view.texts()).toContain("mermaid · 围栏流式输入中");
  expect(view.texts()).toContain("等待围栏闭合 · 暂不渲染");
  expect(view.texts().some((text) => text.includes("P --> Q"))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.mermaid("item_3:mermaid:0")))).toBe(true);

  expect(view.shows(byId(STREAM_IDS.truncationTail("item_3")))).toBe(true);
  expect(view.texts()).toContain("输出已达上限，回复可能不完整");
  expect(view.shows(byId(STREAM_IDS.continueGeneration("item_3")))).toBe(true);

  expect(view.texts()).not.toContain("完成流式展示层");
  expect(view.texts().some((text) => text.includes("纪元"))).toBe(false);
  expect(view.texts().some((text) => text.includes("晶脉节点"))).toBe(false);
  await view.press("label:上下文已压缩");
  expect(view.texts()).toContain("目标 完成流式展示层");
  expect(view.texts().some((text) => text.includes("纪元"))).toBe(false);
  expect(view.texts().some((text) => text.includes("晶脉节点"))).toBe(false);
  expect(view.texts()).toContain("待确认：窄屏 64 列如何处理?");
  // ~keep 对话流由真实事实驱动：活动纪元摘要经 Inspect 等入口查看
  expect(view.texts().some((text) => text.includes("上下文摘要 · seq"))).toBe(false);

  expect(view.texts().some((text) => text.includes("已回退项目文件至检查点 cp_4"))).toBe(true);
  expect(view.texts().some((text) => text.includes("已完成 · 3 步"))).toBe(true);
  expect(view.texts().some((text) => text.includes("已收口"))).toBe(true);
  expect(view.texts().some((text) => text.includes("轮次已取消"))).toBe(true);
  expect(view.texts().some((text) => text.includes("模型调用失败"))).toBe(true);
  expect(view.texts()).toContain("重试本步");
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

  expect(view.shows(byId(STREAM_IDS.execStdout("tool:tc_bash", 0)))).toBe(true);
  expect(view.shows(byId(STREAM_IDS.execStderr("tool:tc_bash", 1)))).toBe(true);
  expect(view.texts(byId(STREAM_IDS.execStdout("tool:tc_bash", 0)))[0]).toContain("ok");
  expect(view.texts(byId(STREAM_IDS.execStderr("tool:tc_bash", 1)))[0]).toContain("warn");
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

test("脱底后显示非抢焦回到最新胶囊，点击后恢复粘底并清除未读", async () => {
  const view = await open("./__tests__/StreamFixture.tsx", { width: 1280, height: 900 });
  expect(view.shows(byId(TRANSCRIPT_IDS.root))).toBe(true);
  expect(view.shows(byId(TRANSCRIPT_IDS.jumpToBottom))).toBe(true);
  expect(view.texts()).toContain("1 条新动态");
  await view.press(byId(TRANSCRIPT_IDS.jumpToBottom));
  expect(view.shows(byId(TRANSCRIPT_IDS.jumpToBottom))).toBe(false);
});
