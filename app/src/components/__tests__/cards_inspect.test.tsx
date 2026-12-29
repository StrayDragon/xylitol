// ~keep
// 介入层与 Inspect 回归：SurfaceCard 6 原语/onBlur/未知块/按需 frame.ticket、DecisionCard 通用字段、InlineBanner 5 类与三子视图分页对比。

import { expect, open, test } from "nsh/test";
import { createAppStore, FRAME_TICKET_TTL_MS } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type {
  FrameTicketResponse,
  ReadCasBlobResponse,
} from "../../protocol";
import { byId } from "../../ui";
import { TOAST_IDS } from "../../ui/ToastOverlay";
import { COMPOSER_IDS } from "../Composer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { FOOTER_IDS } from "../Footer";
import { DECISION_CARD_IDS } from "../DecisionCard";
import { INLINE_BANNER_IDS } from "../InlineBanner";
import { SURFACE_CARD_IDS } from "../SurfaceCard";
import { TOP_TABS_IDS } from "../TopTabs";
import { INSPECT_IDS } from "../inspect/ids";
import { SURFACE_FIXTURE_IDS } from "./SurfaceFixture";
import { DECISION_FIXTURE_IDS } from "./DecisionFixture";
import { INLINE_BANNER_FIXTURE_IDS } from "./InlineBannerFixture";
import { INSPECT_FIXTURE_IDS } from "./InspectFixture";

const SURFACE_FIXTURE = {
  surface_id: "surf_cards",
  kind: "schema",
  schema_version: 1,
  revision: 1,
  title: "发布检查",
  state_text: "发布检查\n负责人: alice\n优先级: high\n备注: ",
  fallback_text: "发布检查降级",
  blocks: [
    { type: "markdown", text: "## 发布前确认\n\n**重要**：涉及 `protocol.rs`" },
    {
      type: "kv",
      items: [
        ["负责人", "alice"],
        ["阶段", "就绪"],
      ],
    },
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
    {
      type: "input",
      id: "note",
      label: "备注",
      value: "",
      placeholder: "补充说明",
    },
    {
      type: "input",
      id: "note2",
      label: "补充",
      value: "",
      placeholder: "第二项",
    },
    {
      type: "table",
      headers: ["阶段", "状态"],
      rows: [["实现", "进行中"]],
    },
    { type: "mystery", payload: { opaque: true } },
  ],
  actions: [{ id: "submit", label: "提交", prompt: "按清单继续" }],
  html: {
    storage: "inline",
    text: "<!doctype html><html><body>rich</body></html>",
  },
  data: {},
};

function surfaceStorage(principal?: Record<string, unknown>): Record<string, string> {
  const storage: Record<string, string> = {
    "xylitol.preview.surfaces": JSON.stringify([SURFACE_FIXTURE]),
  };
  if (principal) storage["xylitol.preview.principal"] = JSON.stringify(principal);
  return storage;
}

test("SurfaceCard 6 原语映射、onBlur 补丁、未知块降级与按需 frame.ticket/30s 刷新", async () => {
  const app = await open("./SurfaceFixture.tsx", {
    storage: surfaceStorage(),
    clock: {},
  });
  expect(app.shows(byId(SURFACE_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始检查");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(SURFACE_CARD_IDS.card("surf_cards")))).toBe(true);
  expect(app.texts().some((text) => text.includes("protocol.rs"))).toBe(true);
  expect(app.texts().some((text) => text.includes("## 发布前确认"))).toBe(false);
  expect(app.texts()).toContain("负责人");
  expect(app.texts()).toContain("alice");
  expect(app.texts()).toContain("阶段");
  expect(app.texts()).toContain("状态");
  expect(app.texts()).toContain("实现");
  expect(app.texts()).toContain("进行中");
  expect(app.texts().some((text) => text.includes("阶段 | 状态"))).toBe(false);

  expect(app.shows(byId(SURFACE_CARD_IDS.unknownBlock("surf_cards", 7)))).toBe(true);
  expect(app.texts().some((text) => text.includes("未知块类型：mystery"))).toBe(true);
  expect(app.shows(byId(SURFACE_CARD_IDS.block("surf_cards", 0)))).toBe(true);

  await app.press(byId(SURFACE_CARD_IDS.check("surf_cards", "todo", "a")));
  expect(app.texts().some((text) => text.includes("- [x] 写测试"))).toBe(true);

  await app.press(byId(SURFACE_CARD_IDS.select("surf_cards", "prio", "low")));
  expect(app.texts().some((text) => text.includes("优先级: low"))).toBe(true);

  await app.type(byId(SURFACE_CARD_IDS.input("surf_cards", "note")), "失焦补丁");
  await app.type(byId(SURFACE_CARD_IDS.input("surf_cards", "note2")), "焦点转移");
  await app.waitUntil(() =>
    app.texts().some((text) => text.includes("备注: 失焦补丁")),
  );

  expect(app.shows(byId(SURFACE_CARD_IDS.rich("surf_cards")))).toBe(true);

  const isTerminal = app.shows(byId(SURFACE_CARD_IDS.richTicket("surf_cards")));
  if (isTerminal) {
    expect(app.shows(byId(SURFACE_CARD_IDS.richOpen("surf_cards")))).toBe(false);
    expect(app.shows(byId(SURFACE_CARD_IDS.richLink("surf_cards")))).toBe(false);

    await app.press(byId(SURFACE_CARD_IDS.richTicket("surf_cards")));
    await app.waitFor(byId(SURFACE_CARD_IDS.richLink("surf_cards")));
    expect(
      app.texts().some((text) => text.includes("http://127.0.0.1:43120/frame?ticket=tk_1")),
    ).toBe(true);
    expect(app.shows(byId(SURFACE_CARD_IDS.richUrl("surf_cards")))).toBe(true);
    expect(app.shows(byId(SURFACE_CARD_IDS.richRefresh("surf_cards")))).toBe(true);
    expect(
      app.texts(byId(SURFACE_CARD_IDS.richExpiry("surf_cards"))).join("").includes("30s"),
    ).toBe(true);

    await app.press(byId(SURFACE_CARD_IDS.richRefresh("surf_cards")));
    await app.waitUntil(() =>
      app.texts().some((text) => text.includes("ticket=tk_2")),
    );

    const clock = app.clock;
    if (clock) {
      await clock.runFor(FRAME_TICKET_TTL_MS + 1_000);
      await app.waitUntil(() =>
        app.texts().some((text) => text.includes("链接已过期")),
      );
      expect(app.shows(byId(SURFACE_CARD_IDS.richLink("surf_cards")))).toBe(false);
      expect(app.shows(byId(SURFACE_CARD_IDS.richRefresh("surf_cards")))).toBe(true);
    }
  } else {
    expect(app.shows(byId(SURFACE_CARD_IDS.richOpen("surf_cards")))).toBe(true);
    expect(app.shows(byId(SURFACE_CARD_IDS.richTicket("surf_cards")))).toBe(false);
  }
});

test("DecisionCard 通用字段高亮/倒计时与 Viewer 只读门控，且 InlineBanner 接入会话", async () => {
  const app = await open("./DecisionFixture.tsx", { clock: {} });
  expect(app.shows(byId(DECISION_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始审批");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_generic")))).toBe(true);
  expect(app.texts().some((text) => text.includes("审批请求 · DriverEscalation"))).toBe(true);
  expect(app.texts().some((text) => text.includes("command: cargo fetch --locked"))).toBe(true);
  expect(
    app.texts().some((text) => text.includes("path: crates/xylitol-cli/src/bridge.rs")),
  ).toBe(true);
  expect(
    app.texts().some((text) => text.includes("reason: 请求访问 crates.io 拉取缺失依赖")),
  ).toBe(true);
  expect(app.texts().some((text) => text.includes("risk_level: medium"))).toBe(true);
  expect(app.texts().some((text) => text.includes("scope: once"))).toBe(true);
  expect(app.texts().some((text) => text.includes("host: index.crates.io"))).toBe(true);
  expect(
    app.texts(byId(DECISION_CARD_IDS.countdown("dec_generic"))).join("").includes("剩余"),
  ).toBe(true);

  expect(app.shows(byId(TOAST_IDS.notice("host_disconnected")))).toBe(true);
  expect(app.shows(byId(TOAST_IDS.noticeIcon("host_disconnected")))).toBe(true);
  expect(app.shows(byId(INLINE_BANNER_IDS.root))).toBe(false);
  expect(app.texts(byId(TOAST_IDS.noticeHeader)).join("")).toContain("持久异常 1 条");
  expect(app.texts(byId(TOAST_IDS.noticeTitle("host_disconnected"))).join("")).toContain(
    "重连",
  );
  expect(app.enabled(byId(TOAST_IDS.noticeAction("host_disconnected")))).toBe(true);
  const notice = app.layout(byId(TOAST_IDS.notice("host_disconnected")));
  const composer = app.layout(byId(COMPOSER_IDS.root));
  const footer = app.layout(byId(FOOTER_IDS.root));
  expect(notice).not.toBeNull();
  expect(composer).not.toBeNull();
  expect(footer).not.toBeNull();
  expect(notice!.x + notice!.width <= composer!.x || notice!.y + notice!.height <= composer!.y).toBe(
    true,
  );
  expect(notice!.y < footer!.y).toBe(true);

  const clock = app.clock;
  if (clock) {
    await clock.runFor(3_000);
    await app.waitUntil(() =>
      app
        .texts(byId(DECISION_CARD_IDS.countdown("dec_generic")))
        .join("")
        .includes("已过期"),
    );
  }

  // ~keep 过期后决策按钮必须禁用且不得再提交，只读围观路径独立验证。
  expect(app.accessibility(byId(DECISION_CARD_IDS.approve("dec_generic")))?.disabled).toBe(true);
  expect(app.accessibility(byId(DECISION_CARD_IDS.deny("dec_generic")))?.disabled).toBe(true);
  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_generic")))).toBe(true);

  const viewer = await open("../../../App.tsx", {
    storage: {
      "xylitol.preview.principal": JSON.stringify({
        actor_id: "invite:inv_decision",
        role: "viewer",
        scope: { kind: "all" },
        invite_id: "inv_decision",
      }),
    },
  });
  expect(viewer.shows(byId(DECISION_CARD_IDS.card("dec_tok_1")))).toBe(true);
  expect(viewer.shows(byId(DECISION_CARD_IDS.readonly("dec_tok_1")))).toBe(true);
  expect(viewer.shows(byId(DECISION_CARD_IDS.approve("dec_tok_1")))).toBe(false);
  expect(viewer.shows(byId(DECISION_CARD_IDS.deny("dec_tok_1")))).toBe(false);
});

test("InlineBanner 5 类持久异常引导、同源标题图标与可复制 export 引导", async () => {
  const app = await open("./InlineBannerFixture.tsx");
  expect(app.shows(byId(INLINE_BANNER_FIXTURE_IDS.root))).toBe(true);

  const cases: Array<{
    kind: "missing_api_key" | "host_disconnected" | "rate_limited" | "budget_exhausted" | "needs_recovery";
    title: string;
    action: string;
  }> = [
    {
      kind: "missing_api_key",
      title: "当前未配置可用模型 API Key",
      action: "/model",
    },
    {
      kind: "host_disconnected",
      title: "与本地守护进程断开连接",
      action: "立即重连",
    },
    {
      kind: "rate_limited",
      title: "模型服务触发限流 (HTTP 429)",
      action: "切换模型",
    },
    {
      kind: "budget_exhausted",
      title: "已触发资源或重试熔断上限",
      action: "在 Inspect 查看",
    },
    {
      kind: "needs_recovery",
      title: "会话存在未确认的异常中断任务",
      action: "人工裁决",
    },
  ];

  for (const item of cases) {
    expect(app.shows(byId(INLINE_BANNER_IDS.card(item.kind)))).toBe(true);
    expect(app.shows(byId(INLINE_BANNER_IDS.icon(item.kind)))).toBe(true);
    expect(app.shows(byId(INLINE_BANNER_IDS.title(item.kind)))).toBe(true);
    expect(app.shows(byId(INLINE_BANNER_IDS.detail(item.kind)))).toBe(true);
    expect(app.shows(byId(INLINE_BANNER_IDS.action(item.kind)))).toBe(true);
    expect(app.texts(byId(INLINE_BANNER_IDS.title(item.kind))).join("")).toContain(
      item.title,
    );
    expect(app.texts(byId(INLINE_BANNER_IDS.action(item.kind))).join("")).toContain(
      item.action,
    );
  }
  expect(
    app.texts(byId(INLINE_BANNER_IDS.exportGuide)).join(""),
  ).toContain("export ANTHROPIC_API_KEY=...");
  expect(app.shows(byId(INLINE_BANNER_IDS.exportCopy))).toBe(true);
  expect(app.enabled(byId(INLINE_BANNER_IDS.exportCopy))).toBe(true);
  await app.press(byId(INLINE_BANNER_IDS.exportCopy));
  expect(app.shows(byId(INLINE_BANNER_IDS.card("missing_api_key")))).toBe(true);
});

test("Inspect 三子视图切换、轨迹过滤/Diff 摘要、载荷分页复制与并排对比", async () => {
  const app = await open("./InspectFixture.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(INSPECT_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始轨迹");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  await app.type(byId(COMPOSER_IDS.input), "/inspect traceAndDiff");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(INSPECT_IDS.workspace));
  await app.waitFor(byId(INSPECT_IDS.view("traceAndDiff")));
  expect(app.shows(byId(TOP_TABS_IDS.root))).toBe(true);
  expect(app.shows(byId(TOP_TABS_IDS.hint))).toBe(true);
  expect(app.texts(byId(TOP_TABS_IDS.hint)).join("")).toContain("Alt+1/2/3");
  await app.waitFor(byId(INSPECT_IDS.traceDiff));

  expect(app.shows(byId(INSPECT_IDS.traceTree))).toBe(true);
  expect(app.shows(byId(INSPECT_IDS.traceFilter))).toBe(true);
  expect(app.texts().some((text) => text.includes("Turn 1"))).toBe(true);
  expect(app.texts().some((text) => text.includes("工具 edit"))).toBe(true);
  const summary = app.texts(byId(INSPECT_IDS.traceSummary)).join("");
  expect(summary).toContain("耗时");
  expect(summary).toContain("tokens");
  expect(summary).toContain("费用");

  await app.type(byId(INSPECT_IDS.traceFilter), "bash");
  await app.waitUntil(() => !app.texts().some((text) => text.includes("工具 edit")));
  expect(app.texts().some((text) => text.includes("工具 bash"))).toBe(true);
  await app.waitUntil(() =>
    app.texts(byId(INSPECT_IDS.traceDetailTitle)).join("").includes("bash"),
  );
  expect(app.texts(byId(INSPECT_IDS.traceDetailTitle)).join("")).not.toContain("edit");
  await app.clear(byId(INSPECT_IDS.traceFilter));

  await app.press(byId(TOP_TABS_IDS.tab("payloadViewer")));
  await app.waitFor(byId(INSPECT_IDS.view("payloadViewer")));
  await app.waitFor(byId(INSPECT_IDS.payloadEditor));
  expect(
    app.texts(byId(INSPECT_IDS.payloadHint)).join(""),
  ).toContain("Ctrl+Shift+[ / ] 折叠/展开代码块");
  expect(app.shows(byId(INSPECT_IDS.payloadCopy))).toBe(true);
  await app.waitUntil(() =>
    app.texts(byId(INSPECT_IDS.payloadEditor)).join("").includes("hello mermaid"),
  );

  await app.press(byId(INSPECT_IDS.payloadNode("llm:fact_llm_2:request")));
  await app.waitUntil(() =>
    app.texts(byId(INSPECT_IDS.payloadPage)).join("").includes("已载 64.0 KiB /"),
  );
  expect(app.enabled(byId(INSPECT_IDS.payloadLoadMore))).toBe(true);

  await app.press(byId(INSPECT_IDS.payloadLoadMore));
  await app.waitUntil(() => !app.enabled(byId(INSPECT_IDS.payloadLoadMore)));
  expect(
    app.texts(byId(INSPECT_IDS.payloadPage)).join(""),
  ).toContain("已载 68.4 KiB / 68.4 KiB");

  await app.press(byId(INSPECT_IDS.payloadCopy));
  await app.waitUntil(() =>
    app.texts().some((text) => text.includes("已复制 JSON")),
  );

  await app.press(byId(TOP_TABS_IDS.tab("compare")));
  await app.waitFor(byId(INSPECT_IDS.view("compare")));
  await app.waitFor(byId(INSPECT_IDS.compareSummary));
  const compareSummary = app.texts(byId(INSPECT_IDS.compareSummary)).join("");
  expect(compareSummary).toContain("耗时 1.92s → 1.58s");
  expect(compareSummary).toContain("费用 $0.04 → $0.07");
  expect(compareSummary).toContain("模型 claude-sonnet-4 → gpt-4.1");
  expect(compareSummary).toContain("cache 75% → 0%");
  expect(compareSummary).toContain("effort");
  expect(compareSummary).toContain("Prefix 变更");
  const tools = app.texts(byId(INSPECT_IDS.compareTools)).join("");
  expect(tools).toContain("edit");
  expect(tools).toContain("bash");
  expect(app.shows(byId(INSPECT_IDS.compareDiff))).toBe(true);
  expect(app.shows(byId(INSPECT_IDS.compareDifference(0)))).toBe(true);

  await app.press(byId(INSPECT_IDS.compareOption("left", "turn:1")));
  await app.waitUntil(() => app.texts().some((text) => text.includes("两侧结构一致")));

  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
  expect(app.shows(byId(INSPECT_IDS.workspace))).toBe(false);

  await app.type(byId(COMPOSER_IDS.input), "/debug compare");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(INSPECT_IDS.view("compare")));
  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));

  await app.keyboard.press("alt+2");
  await app.waitFor(byId(INSPECT_IDS.view("payloadViewer")));
  await app.keyboard.press("alt+1");
  await app.waitFor(byId(INSPECT_IDS.view("traceAndDiff")));
  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
});

class DeferredTransport extends MemoryMockTransport {
  ticketResolvers: Array<(value: FrameTicketResponse) => void> = [];
  casResolvers: Array<(value: ReadCasBlobResponse) => void> = [];

  async requestFrameTicket(
    _threadId: string,
    _surfaceId: string,
  ): Promise<FrameTicketResponse> {
    return await new Promise<FrameTicketResponse>((resolve) => {
      this.ticketResolvers.push(resolve);
    });
  }

  async readCasBlob(
    _blake3: string,
    _offset?: number,
    _maxBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    return await new Promise<ReadCasBlobResponse>((resolve) => {
      this.casResolvers.push(resolve);
    });
  }
}

test("store 薄动作按序号丢弃乱序 frame.ticket 与 readCasBlob 旧响应", async () => {
  const transport = new DeferredTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  const ticketOld = store.requestFrameTicket("surf_seq");
  const ticketNew = store.requestFrameTicket("surf_seq");
  transport.ticketResolvers[1]({
    frame_url: "http://127.0.0.1/frame?ticket=tk_new",
  });
  transport.ticketResolvers[0]({
    frame_url: "http://127.0.0.1/frame?ticket=tk_old",
  });
  expect(await ticketOld).toBe(null);
  const latest = await ticketNew;
  expect(latest?.url).toContain("tk_new");
  expect(store.frameTickets()["surf_seq"]?.url).toContain("tk_new");

  const casOld = store.readCasBlob("blake_seq", 0, 8);
  const casNew = store.readCasBlob("blake_seq", 0, 8);
  transport.casResolvers[1]({
    blake3: "blake_seq",
    content: "second",
    is_utf8: true,
    byte_len: 12,
    offset: 0,
    truncated: false,
  });
  transport.casResolvers[0]({
    blake3: "blake_seq",
    content: "first",
    is_utf8: true,
    byte_len: 12,
    offset: 0,
    truncated: false,
  });
  expect(await casOld).toBe(null);
  expect((await casNew)?.content).toBe("second");
  store.dispose();
});
