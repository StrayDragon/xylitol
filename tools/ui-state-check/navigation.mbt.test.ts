// ~keep
// 单真源 XState v5 模型驱动穷举校验（MBT）：直接消费运行时 app/src/navigation.ts，零双写镜像。
// 布局不变量（Slot/PaneGroup/View 单一归属、primary/split 约束、openIntent 空间门控）由 dockLayout.validateDockLayout 统一判定。

import { describe, expect, test } from "bun:test";
import { getShortestPaths } from "xstate/graph";
import {
  canShowDocks,
  createInitialNavigationState,
  createUiNavigationMachine,
  headerModeFor,
  transitionNavigation,
  type DockEdge,
  type DockLayoutCommand,
  type OverlayState,
  type UiNavigationEvent,
} from "../../app/src/navigation";
import { docksEqual, validateDockLayout } from "../../app/src/dockLayout";

const OVERLAY_KINDS: Exclude<OverlayState, "none">[] = [
  "completion",
  "commandPalette",
  "modelPicker",
  "threadsAndMcp",
  "editorModal",
  "helpSheet",
  "imageLightbox",
];

function layout(command: DockLayoutCommand): UiNavigationEvent {
  return { type: "DOCK_LAYOUT", command };
}

function replayEvents(
  initialOverrides: Parameters<typeof createInitialNavigationState>[0],
  events: readonly UiNavigationEvent[],
) {
  let state = createInitialNavigationState(initialOverrides);
  for (const event of events) {
    if (String(event.type).startsWith("xstate.")) continue;
    state = transitionNavigation(state, event).state;
  }
  return state;
}

function primaryId(state: ReturnType<typeof createInitialNavigationState>, edge: DockEdge) {
  return state.context.docks[edge].group.primary?.id ?? null;
}

function splitId(state: ReturnType<typeof createInitialNavigationState>, edge: DockEdge) {
  return state.context.docks[edge].group.split?.id ?? null;
}

function ownedIds(state: ReturnType<typeof createInitialNavigationState>, edge: DockEdge) {
  return state.context.docks[edge].group.views.map((view) => view.id);
}

function expectLayoutInvariants(state: ReturnType<typeof createInitialNavigationState>) {
  const ctx = state.context;
  const canShow = canShowDocks({
    viewportClass: ctx.viewportClass,
    viewportCols: ctx.viewportCols,
  });
  expect(validateDockLayout(ctx.docks)).toEqual([]);
  for (const edge of ["left", "right"] as const) {
    expect(ctx.docks[edge].open).toBe(ctx.docks[edge].openIntent && canShow);
  }
}

describe("XState v5 single-source MBT on app/src/navigation.ts", () => {
  function verifyReachableGraph(paths: ReturnType<typeof getShortestPaths<never, never>>) {
    for (const path of paths) {
      expectLayoutInvariants(path.state as never);
    }

    // ~keep 纯函数重放开销随路径数线性增长，按确定性等距抽样覆盖全图；布局引用/内容必须逐字段一致。
    const stride = Math.ceil(paths.length / 4000);
    for (const path of paths.filter((_, index) => index % stride === 0)) {
      const steps = path.steps.map((step) => step.event as UiNavigationEvent);
      const actual = replayEvents({ isReadOnly: false, viewportClass: "wide" }, steps);
      const expectedValue = path.state.value as {
        screen: string;
        overlay: string;
        toast: string;
      };
      const ctx = path.state.context;

      // ~keep 校验结构不变量：顶栏仅在 S3_Inspect；窄屏不覆写 Dock 打开意图（由视图按宽度隐藏）；宽屏 Diff 用 split，其余 unified。
      expect(ctx.topTabsVisible).toBe(expectedValue.screen === "S3_Inspect");
      expect(ctx.viewportCols).toBeGreaterThan(0);
      if (ctx.viewportClass !== "wide") {
        expect(ctx.diffLayout).toBe("unified");
      } else {
        expect(ctx.diffLayout).toBe("split");
      }

      expect(actual.screen).toBe(expectedValue.screen);
      expect(actual.overlay).toBe(expectedValue.overlay);
      expect(actual.toast).toBe(expectedValue.toast);
      expect(actual.context.topTabsVisible).toBe(ctx.topTabsVisible);
      expect(actual.context.diffLayout).toBe(ctx.diffLayout);
      expect(actual.context.returnScreen).toBe(ctx.returnScreen);
      expect(actual.context.dockViewMenu?.edge ?? null).toBe(
        ctx.dockViewMenu?.edge ?? null,
      );
      expect(docksEqual(actual.context.docks, ctx.docks)).toBe(true);
      expectLayoutInvariants(actual);
    }
  }

  // ~keep 全可达状态图为 Overlay × 导航上下文 × Dock 布局上下文的笛卡尔积，按事件族拆分以控制穷举规模。
  test("导航与 Overlay 全可达状态图不变量验证与纯函数重放 100% 一致", () => {
    const machine = createUiNavigationMachine({ isReadOnly: false, viewportClass: "wide" });
    const paths = getShortestPaths(machine as never, {
      events: [
        { type: "SUBMIT_PROMPT" },
        { type: "OPEN_THREAD" },
        { type: "NEW_THREAD" },
        { type: "OPEN_INSPECT", tab: "payloadViewer" },
        { type: "CLOSE_INSPECT" },
        { type: "CLOSE_DOCK", edge: "left" },
        { type: "CLOSE_DOCK", edge: "right" },
        { type: "TOGGLE_DOCK", edge: "left" },
        { type: "TOGGLE_DOCK", edge: "right" },
        ...OVERLAY_KINDS.map((kind): UiNavigationEvent => ({ type: "OPEN_OVERLAY", kind })),
        { type: "PUSH_TOAST" },
        { type: "TOAST_TIMEOUT" },
        { type: "RESIZE", viewportClass: "narrow", cols: 79 },
        { type: "RESIZE", viewportClass: "standard", cols: 85 },
        { type: "RESIZE", viewportClass: "standard", cols: 100 },
        { type: "RESIZE", viewportClass: "wide", cols: 120 },
        { type: "ESC" },
      ],
    });
    expect(paths.length).toBeGreaterThan(20);
    verifyReachableGraph(paths as never);
  });

  test("Dock 布局指令全可达状态图：跨栏移动、分屏合并与开栏重开始终满足单一归属和空间门控", () => {
    const machine = createUiNavigationMachine({ isReadOnly: false, viewportClass: "wide" });
    // ~keep getShortestPaths 对并行状态机呈近似笛卡尔膨胀；保持该事件集有界，新增 Dock 指令用下方定向状态流转测试覆盖。
    const paths = getShortestPaths(machine as never, {
      events: [
        layout({ type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp" }),
        layout({ type: "SPLIT_PANE", edge: "left", view: "files" }),
        layout({ type: "MERGE_PANE", edge: "left" }),
        layout({ type: "MOVE_VIEW", view: "threads", from: "left", to: "right" }),
        layout({
          type: "MOVE_VIEW",
          view: "files",
          from: "left",
          to: "right",
          placement: "upper",
        }),
        layout({
          type: "MOVE_VIEW",
          view: "inspect",
          from: "right",
          to: "left",
          placement: "lower",
        }),
        layout({ type: "OPEN_VIEW", edge: "right", view: "threads" }),
        layout({ type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.3 }),
        layout({ type: "SET_WIDTH_RATIO", edge: "left", ratio: 0.6 }),
        { type: "TOGGLE_DOCK", edge: "left" },
        { type: "TOGGLE_DOCK", edge: "right" },
        { type: "CLOSE_DOCK", edge: "left" },
        { type: "CLOSE_DOCK", edge: "right" },
        { type: "RESIZE", viewportClass: "narrow", cols: 79 },
        { type: "RESIZE", viewportClass: "wide", cols: 120 },
        { type: "PUSH_TOAST" },
        { type: "TOAST_TIMEOUT" },
        { type: "ESC" },
      ],
    });
    expect(paths.length).toBeGreaterThan(20);
    verifyReachableGraph(paths as never);
  });

  test("headerMode 由 surface + scene 派生；topTabsVisible 只表示 Inspect Tabs", () => {
    expect(headerModeFor("tui", "S1_Start")).toBe("hidden");
    expect(headerModeFor("tui", "S2_Conversation")).toBe("hidden");
    expect(headerModeFor("tui", "S3_Inspect")).toBe("inspectTabs");
    expect(headerModeFor("webApp", "S1_Start")).toBe("minimal");
    expect(headerModeFor("webApp", "S2_Conversation")).toBe("minimal");
    expect(headerModeFor("webApp", "S3_Inspect")).toBe("inspectTabs");

    let state = createInitialNavigationState({ surface: "webApp" });
    expect(state.context.topTabsVisible).toBe(false);
    expect(headerModeFor(state.context.surface, state.screen)).toBe("minimal");
    state = transitionNavigation(state, { type: "OPEN_INSPECT" }).state;
    expect(state.context.topTabsVisible).toBe(true);
    expect(headerModeFor(state.context.surface, state.screen)).toBe("inspectTabs");
    state = transitionNavigation(state, { type: "CLOSE_INSPECT" }).state;
    expect(state.context.topTabsVisible).toBe(false);
    expect(headerModeFor(state.context.surface, state.screen)).toBe("minimal");
  });

  test("canShowDocks 是能力条件：尺寸不足时隐藏 Dock、回落目标且不改写打开意图", () => {
    expect(canShowDocks({ viewportClass: "narrow", viewportCols: 79 })).toBe(false);
    expect(canShowDocks({ viewportClass: "standard", viewportCols: 86 })).toBe(true);
    expect(canShowDocks({ viewportClass: "standard", viewportCols: 100 })).toBe(true);

    const initial = createInitialNavigationState({
      viewportClass: "narrow",
      viewportCols: 79,
    });
    const left = transitionNavigation(initial, { type: "TOGGLE_DOCK", edge: "left" });
    expect(left.state.overlay).toBe("threadsAndMcp");
    expect(left.state.context.docks.left.open).toBe(false);
    expect(left.state.context.docks.left.openIntent).toBe(false);
    expect(left.state.context.topTabsVisible).toBe(false);

    const right = transitionNavigation(initial, { type: "TOGGLE_DOCK", edge: "right" });
    expect(right.state.screen).toBe("S3_Inspect");
    expect(right.state.context.docks.right.open).toBe(false);
    expect(right.state.context.docks.right.openIntent).toBe(false);
    expect(right.state.context.topTabsVisible).toBe(true);

    const overlayOpen = transitionNavigation(left.state, { type: "TOGGLE_DOCK", edge: "left" });
    expect(overlayOpen.changed).toBe(false);
    expect(overlayOpen.state.overlay).toBe("threadsAndMcp");

    const inspectOpen = transitionNavigation(right.state, { type: "TOGGLE_DOCK", edge: "right" });
    expect(inspectOpen.changed).toBe(false);
    expect(inspectOpen.state.screen).toBe("S3_Inspect");

    const palette = transitionNavigation(initial, {
      type: "OPEN_OVERLAY",
      kind: "commandPalette",
    }).state;
    expect(transitionNavigation(palette, { type: "TOGGLE_DOCK", edge: "left" }).changed).toBe(false);
    expect(transitionNavigation(palette, { type: "TOGGLE_DOCK", edge: "right" }).changed).toBe(false);

    const wide = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    const widePalette = transitionNavigation(wide, {
      type: "OPEN_OVERLAY",
      kind: "commandPalette",
    }).state;
    expect(transitionNavigation(widePalette, { type: "TOGGLE_DOCK", edge: "left" }).changed).toBe(false);
    expect(transitionNavigation(widePalette, { type: "TOGGLE_DOCK", edge: "right" }).changed).toBe(false);
  });

  test("RESIZE 仅改变显示能力并保留意图，CLOSE_DOCK 显式清除意图，Dock 两侧独立", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "right" }).state;
    expect(state.context.docks.left.open).toBe(true);
    expect(state.context.docks.left.openIntent).toBe(true);
    expect(state.context.docks.right.open).toBe(true);
    expect(state.context.docks.right.openIntent).toBe(true);
    expect(state.context.docks.left.group.primary?.id).toBe("threads");
    expect(state.context.docks.left.group.split).toBeNull();
    expect(state.context.docks.right.group.primary?.id).toBe("inspect");
    expect(state.context.docks.right.group.split).toBeNull();
    expect(ownedIds(state, "left")).toEqual([
      "threads",
      "mcp",
      "btw",
      "files",
      "outline",
      "tasks",
      "logs",
      "diffs",
    ]);
    expect(ownedIds(state, "right")).toEqual(["inspect", "surface"]);
    expectLayoutInvariants(state);

    const resized = transitionNavigation(state, {
      type: "RESIZE",
      viewportClass: "narrow",
      cols: 79,
    }).state;
    expect(resized.context.viewportCols).toBe(79);
    expect(resized.context.docks.left.open).toBe(false);
    expect(resized.context.docks.right.open).toBe(false);
    expect(resized.context.docks.left.openIntent).toBe(true);
    expect(resized.context.docks.right.openIntent).toBe(true);
    expect(canShowDocks(resized.context)).toBe(false);
    expectLayoutInvariants(resized);

    const fallback = transitionNavigation(resized, { type: "TOGGLE_DOCK", edge: "left" });
    expect(fallback.state.overlay).toBe("threadsAndMcp");
    expect(fallback.state.context.docks.left.open).toBe(false);
    expect(fallback.state.context.docks.left.openIntent).toBe(true);
    expect(fallback.state.context.docks.left.group.primary?.id).toBe("threads");

    const closed = transitionNavigation(state, { type: "CLOSE_DOCK", edge: "left" });
    expect(closed.state.context.docks.left.open).toBe(false);
    expect(closed.state.context.docks.left.openIntent).toBe(false);
    expect(closed.state.context.docks.right.open).toBe(true);
    expect(closed.state.overlay).toBe("none");
    expect(ownedIds(closed.state, "left")).toEqual(ownedIds(state, "left"));
    const noop = transitionNavigation(closed.state, { type: "CLOSE_DOCK", edge: "left" });
    expect(noop.changed).toBe(false);

    const resizedAgain = transitionNavigation(resized, {
      type: "RESIZE",
      viewportClass: "wide",
      cols: 120,
    }).state;
    expect(resizedAgain.context.docks.left.open).toBe(true);
    expect(resizedAgain.context.docks.right.open).toBe(true);
    expect(resizedAgain.context.docks.left.openIntent).toBe(true);
    expectLayoutInvariants(resizedAgain);
  });

  test("MOVE_VIEW 跨栏：插入目标首位并激活；源栏选相邻或分屏自动合并；排空关闭并清意图", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp" },
    }).state;
    expect(primaryId(state, "left")).toBe("mcp");
    let moved = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "MOVE_VIEW", view: "mcp", from: "left", to: "right" },
    });
    expect(moved.changed).toBe(true);
    expect(moved.state.context.docks.left.open).toBe(true);
    expect(moved.state.context.docks.left.openIntent).toBe(true);
    expect(primaryId(moved.state, "left")).toBe("btw");
    expect(moved.state.context.docks.right.open).toBe(true);
    expect(moved.state.context.docks.right.openIntent).toBe(true);
    expect(ownedIds(moved.state, "right")[0]).toBe("mcp");
    expect(primaryId(moved.state, "right")).toBe("mcp");
    expect(validateDockLayout(moved.state.context.docks)).toEqual([]);

    // ~keep 分屏中移走上方视图：下方视图自动合并升为单栏主视图。
    state = transitionNavigation(moved.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SPLIT_PANE", edge: "left", view: "files" },
    }).state;
    expect(primaryId(state, "left")).toBe("btw");
    expect(splitId(state, "left")).toBe("files");
    moved = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "MOVE_VIEW", view: "btw", from: "left", to: "right" },
    });
    expect(moved.changed).toBe(true);
    expect(primaryId(moved.state, "left")).toBe("files");
    expect(splitId(moved.state, "left")).toBeNull();
    expect(moved.state.context.docks.left.open).toBe(true);
    expect(ownedIds(moved.state, "right")[0]).toBe("btw");
    expect(primaryId(moved.state, "right")).toBe("btw");
    expect(validateDockLayout(moved.state.context.docks)).toEqual([]);

    // ~keep 目标栏原本分屏：tabStrip 移动替换上方并保留下方分屏。
    state = transitionNavigation(moved.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SPLIT_PANE", edge: "right", view: "surface" },
    }).state;
    moved = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "MOVE_VIEW", view: "threads", from: "left", to: "right" },
    });
    expect(primaryId(moved.state, "right")).toBe("threads");
    expect(splitId(moved.state, "right")).toBe("surface");
    expectLayoutInvariants(moved.state);

    // ~keep 关闭的源栏移走最后一个 View：源栏保持关闭，目标栏打开意图生效。
    const initial = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    const transfer = transitionNavigation(initial, {
      type: "DOCK_LAYOUT",
      command: { type: "MOVE_VIEW", view: "surface", from: "right", to: "left" },
    });
    expect(transfer.changed).toBe(true);
    expect(transfer.state.context.docks.right.open).toBe(false);
    expect(transfer.state.context.docks.right.openIntent).toBe(false);
    expect(primaryId(transfer.state, "right")).toBe("inspect");
    expect(transfer.state.context.docks.left.open).toBe(true);
    expect(transfer.state.context.docks.left.openIntent).toBe(true);
    expect(ownedIds(transfer.state, "left")[0]).toBe("surface");
    expect(primaryId(transfer.state, "left")).toBe("surface");
    expectLayoutInvariants(transfer.state);

    // ~keep 排空左栏：逐页移出直至关闭并清除意图。
    let drain = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    drain = transitionNavigation(drain, { type: "TOGGLE_DOCK", edge: "left" }).state;
    for (const view of [...ownedIds(drain, "left")]) {
      drain = transitionNavigation(drain, {
        type: "DOCK_LAYOUT",
        command: { type: "MOVE_VIEW", view, from: "left", to: "right" },
      }).state;
      expect(validateDockLayout(drain.context.docks)).toEqual([]);
    }
    expect(drain.context.docks.left.open).toBe(false);
    expect(drain.context.docks.left.openIntent).toBe(false);
    expect(ownedIds(drain, "left")).toEqual([]);
    expect(drain.context.docks.left.group.primary).toBeNull();
    expect(drain.context.docks.left.group.split).toBeNull();
    expectLayoutInvariants(drain);
  });

  test("SPLIT_PANE / MERGE_PANE / SET_ACTIVE_VIEW / 落点 placement 遵守单面板组不变量", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "right" }).state;

    let result = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "SPLIT_PANE", edge: "left", view: "files" },
    });
    expect(result.changed).toBe(true);
    expect(primaryId(result.state, "left")).toBe("threads");
    expect(splitId(result.state, "left")).toBe("files");
    expectLayoutInvariants(result.state);

    // ~keep 当前视图不能与自身分屏；他栏视图不能直接进入本栏分屏。
    const same = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SPLIT_PANE", edge: "left", view: "threads" },
    });
    expect(same.changed).toBe(false);
    const foreign = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SPLIT_PANE", edge: "left", view: "inspect" },
    });
    expect(foreign.changed).toBe(false);

    // ~keep 本栏切到当前下方视图：上下交换而不是重复拥有同一 View。
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_ACTIVE_VIEW", edge: "left", view: "files", pane: "primary" },
    });
    expect(primaryId(result.state, "left")).toBe("files");
    expect(splitId(result.state, "left")).toBe("threads");
    expectLayoutInvariants(result.state);

    // ~keep 下方分屏直接切换 View。
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_ACTIVE_VIEW", edge: "left", view: "logs", pane: "split" },
    });
    expect(primaryId(result.state, "left")).toBe("files");
    expect(splitId(result.state, "left")).toBe("logs");
    expectLayoutInvariants(result.state);

    // ~keep 比例与宽度比例钳制。
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.01 },
    });
    expect(result.state.context.docks.left.group.paneRatios[0]).toBeCloseTo(0.2, 9);
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.99 },
    });
    expect(result.state.context.docks.left.group.paneRatios[0]).toBeCloseTo(0.8, 9);
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_WIDTH_RATIO", edge: "left", ratio: 99 },
    });
    expect(result.state.context.docks.left.widthRatio).toBe(1);
    expect(validateDockLayout(result.state.context.docks)).toEqual([]);

    // ~keep MERGE_PANE 回到单栏并保留上方视图。
    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "MERGE_PANE", edge: "left" },
    });
    expect(splitId(result.state, "left")).toBeNull();
    expect(primaryId(result.state, "left")).toBe("files");
    expectLayoutInvariants(result.state);

    // ~keep 拖到下半区：目标栏原主视图留上、moved 成为下方分屏。
    result = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: {
        type: "MOVE_VIEW",
        view: "files",
        from: "left",
        to: "right",
        placement: "lower",
      },
    });
    expect(primaryId(result.state, "right")).toBe("inspect");
    expect(splitId(result.state, "right")).toBe("files");
    expectLayoutInvariants(result.state);

    // ~keep 拖到上半区：单栏目标拼成 moved 在上、原主视图在下。
    result = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: {
        type: "MOVE_VIEW",
        view: "files",
        from: "left",
        to: "right",
        placement: "upper",
      },
    });
    expect(primaryId(result.state, "right")).toBe("files");
    expect(splitId(result.state, "right")).toBe("inspect");
    expectLayoutInvariants(result.state);
  });

  test("三分屏 CLOSE_PANE 与 SET_PANE_RATIOS 经导航状态机归约后保持不变量", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    for (const view of ["files", "logs"]) {
      state = transitionNavigation(state, {
        type: "DOCK_LAYOUT",
        command: { type: "SPLIT_PANE", edge: "left", view },
      }).state;
    }
    expect(state.context.docks.left.group.panes.map((pane) => pane.id)).toEqual([
      "threads",
      "files",
      "logs",
    ]);
    let result = transitionNavigation(state, {
      type: "DOCK_LAYOUT",
      command: { type: "SET_PANE_RATIOS", edge: "left", ratios: [0.2, 0.3, 0.5] },
    });
    expect(result.changed).toBe(true);
    expect(result.state.context.docks.left.group.paneRatios[0]).toBeCloseTo(0.2, 9);
    expect(result.state.context.docks.left.group.paneRatios[1]).toBeCloseTo(0.3, 9);
    expect(result.state.context.docks.left.group.paneRatios[2]).toBeCloseTo(0.5, 9);
    expectLayoutInvariants(result.state);

    result = transitionNavigation(result.state, {
      type: "DOCK_LAYOUT",
      command: { type: "CLOSE_PANE", edge: "left", paneIndex: 1 },
    });
    expect(result.changed).toBe(true);
    expect(result.state.context.docks.left.group.panes.map((pane) => pane.id)).toEqual([
      "threads",
      "logs",
    ]);
    expect(
      result.state.context.docks.left.group.paneRatios.reduce(
        (sum, value) => sum + value,
        0,
      ),
    ).toBeCloseTo(1, 9);
    expectLayoutInvariants(result.state);

    // ~keep 单分屏关闭当前视图切相邻视图，栏保持打开。
    let single = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    single = transitionNavigation(single, { type: "TOGGLE_DOCK", edge: "left" }).state;
    const closed = transitionNavigation(single, {
      type: "DOCK_LAYOUT",
      command: { type: "CLOSE_PANE", edge: "left", paneIndex: 0 },
    }).state;
    expect(closed.context.docks.left.open).toBe(true);
    expect(ownedIds(closed, "left")).not.toContain("threads");
    expect(closed.context.docks.left.group.panes.map((pane) => pane.id)).toEqual(["mcp"]);
    expectLayoutInvariants(closed);
  });

  test("单栏 SPLIT_PANE + CLOSE_PANE(0/1/2) + OPEN_DOCK_VIEW_MENU 有界穷举不变量", () => {
    const machine = createUiNavigationMachine({ isReadOnly: false, viewportClass: "wide" });
    const paths = getShortestPaths(machine as never, {
      events: [
        { type: "TOGGLE_DOCK", edge: "left" },
        layout({ type: "SPLIT_PANE", edge: "left", view: "files" }),
        layout({ type: "CLOSE_PANE", edge: "left", paneIndex: 0 }),
        layout({ type: "CLOSE_PANE", edge: "left", paneIndex: 1 }),
        layout({ type: "CLOSE_PANE", edge: "left", paneIndex: 2 }),
        { type: "OPEN_DOCK_VIEW_MENU", edge: "left", paneIndex: 0 },
        { type: "OPEN_DOCK_VIEW_MENU", edge: "left", paneIndex: 2 },
        { type: "CLOSE_DOCK_VIEW_MENU" },
        { type: "ESC" },
      ],
    });
    expect(paths.length).toBeGreaterThan(20);
    verifyReachableGraph(paths as never);
  });

  test("TOGGLE_DOCK 空栏重开按默认视图补齐且不重复接管他栏 View；OPEN_VIEW 统一打开/移动", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    for (const view of [...ownedIds(state, "left")]) {
      state = transitionNavigation(state, {
        type: "DOCK_LAYOUT",
        command: { type: "MOVE_VIEW", view, from: "left", to: "right" },
      }).state;
    }
    expect(state.context.docks.left.open).toBe(false);
    expect(ownedIds(state, "left")).toEqual([]);
    expect(ownedIds(state, "right")).toContain("threads");
    expect(ownedIds(state, "right")).toContain("inspect");
    expectLayoutInvariants(state);

    // ~keep 默认页全部被右栏拥有：重开左栏保持空组（不重复接管），呈现空态而非重复归属。
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    expect(state.context.docks.left.open).toBe(true);
    expect(ownedIds(state, "left")).toEqual([]);
    expect(state.context.docks.left.group.primary).toBeNull();
    expectLayoutInvariants(state);

    const foreign = transitionNavigation(state, layout({ type: "SET_ACTIVE_VIEW", edge: "left", view: "threads" }));
    expect(foreign.changed).toBe(false);

    // ~keep OPEN_VIEW：归属他栏则移动插入目标首位并激活，且打开目标栏。
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, layout({ type: "OPEN_VIEW", edge: "left", view: "threads" })).state;
    expect(state.context.docks.left.open).toBe(true);
    expect(state.context.docks.left.openIntent).toBe(true);
    expect(primaryId(state, "left")).toBe("threads");
    expect(ownedIds(state, "left")[0]).toBe("threads");
    expect(ownedIds(state, "right")).not.toContain("threads");
    expectLayoutInvariants(state);

    // ~keep OPEN_VIEW 本栏已拥有：只切换并打开意图，不改归属顺序。
    const withFiles = transitionNavigation(
      state,
      layout({ type: "MOVE_VIEW", view: "files", from: "right", to: "left" }),
    ).state;
    expect(ownedIds(withFiles, "left")).toEqual(["files", "threads"]);
    const before = ownedIds(withFiles, "left");
    const switched = transitionNavigation(withFiles, layout({ type: "OPEN_VIEW", edge: "left", view: "threads" }));
    expect(primaryId(switched.state, "left")).toBe("threads");
    expect(ownedIds(switched.state, "left")).toEqual(before);
    expectLayoutInvariants(switched.state);

    // ~keep OPEN_VIEW 他栏拥有且目标栏原分屏：跨栏移动接管目标上方并保留原下方分屏；当前视图仍在他栏则回退到普通切换。
    let target = transitionNavigation(switched.state, layout({ type: "OPEN_VIEW", edge: "right", view: "files" })).state;
    expect(target.context.docks.right.open).toBe(true);
    target = transitionNavigation(target, layout({ type: "SPLIT_PANE", edge: "right", view: "surface" })).state;
    expect(splitId(target, "right")).toBe("surface");
    const opened = transitionNavigation(target, layout({ type: "OPEN_VIEW", edge: "right", view: "logs" }));
    expect(primaryId(opened.state, "right")).toBe("logs");
    expect(splitId(opened.state, "right")).toBe("surface");
    expect(ownedIds(opened.state, "right")[0]).toBe("files");
    expect(ownedIds(opened.state, "left")).not.toContain("files");
    expectLayoutInvariants(opened.state);

    const movedIn = transitionNavigation(
      target,
      layout({ type: "OPEN_VIEW", edge: "left", view: "mcp" }),
    ).state;
    expect(primaryId(movedIn, "left")).toBe("mcp");
    expect(ownedIds(movedIn, "left")[0]).toBe("mcp");
    expect(splitId(movedIn, "left")).toBeNull();
    expectLayoutInvariants(movedIn);
  });

  test("所有非空 Overlay 均存在唯一且无死锁的 ESC 退出口", () => {
    for (const kind of OVERLAY_KINDS) {
      let state = createInitialNavigationState();
      state = transitionNavigation(state, { type: "OPEN_OVERLAY", kind }).state;
      expect(state.overlay).toBe(kind);
      const exited = transitionNavigation(state, { type: "ESC" });
      expect(exited.state.overlay).toBe("none");
      expect(exited.changed).toBe(true);
    }
  });

  test("只读 Viewer 角色严格拦截 SUBMIT_PROMPT 与 NEW_THREAD，允许只读导航与 Inspect", () => {
    const machine = createUiNavigationMachine({ isReadOnly: true });
    const paths = getShortestPaths(machine as never, {
      events: [
        { type: "SUBMIT_PROMPT" },
        { type: "OPEN_THREAD" },
        { type: "NEW_THREAD" },
        { type: "OPEN_INSPECT", tab: "compare" },
        { type: "CLOSE_INSPECT" },
      ],
    });
    for (const path of paths) {
      const steps = path.steps.map((step) => step.event as UiNavigationEvent);
      const actual = replayEvents({ isReadOnly: true }, steps);
      const expectedValue = path.state.value as { screen: string };
      expect(actual.screen).toBe(expectedValue.screen);
    }
    const blockedSubmit = transitionNavigation(createInitialNavigationState({ isReadOnly: true }), {
      type: "SUBMIT_PROMPT",
    });
    expect(blockedSubmit.changed).toBe(false);
    expect(blockedSubmit.state.screen).toBe("S1_Start");
  });

  test("分级 ESC 优先级：Overlay > Running > Inspect，Toast 不参与退栈", () => {
    let state = createInitialNavigationState({ isRunning: true });
    state = transitionNavigation(state, { type: "OPEN_INSPECT" }).state;
    state = transitionNavigation(state, { type: "PUSH_TOAST" }).state;
    state = transitionNavigation(state, { type: "OPEN_OVERLAY", kind: "helpSheet" }).state;

    const s1 = transitionNavigation(state, { type: "ESC" });
    expect(s1.state.overlay).toBe("none");

    const s2 = transitionNavigation(s1.state, { type: "ESC" });
    expect(s2.effects).toEqual(["cancel_turn_and_pause_queue"]);
    expect(s2.state.context.isRunning).toBe(true);
    expect(s2.state.context.cancelling).toBe(true);

    // ~keep 取消尚未落盘前再次 Esc 必须幂等重发 cancelTurn，不得吞键或提前退出 Inspect。
    const s3 = transitionNavigation(s2.state, { type: "ESC" });
    expect(s3.effects).toEqual(["cancel_turn_and_pause_queue"]);
    expect(s3.state.screen).toBe("S3_Inspect");
    const cleared = transitionNavigation(s3.state, {
      type: "SYNC_FLAGS",
      isRunning: false,
      cancelling: false,
    }).state;

    const s4 = transitionNavigation(cleared, { type: "ESC" });
    expect(s4.state.screen).toBe("S1_Start");

    const s5 = transitionNavigation(s4.state, { type: "ESC" });
    expect(s5.changed).toBe(false);
    expect(s5.state.toast).toBe("visible");

    const s6 = transitionNavigation(s5.state, { type: "ESC" });
    expect(s6.state.toast).toBe("visible");

    const timeout = transitionNavigation(s6.state, { type: "TOAST_TIMEOUT" });
    expect(timeout.state.toast).toBe("idle");
  });

  test("returnScreen 与 dockViewMenu 收口：S1/S2 进 Inspect 退出回原屏，Dock 布局指令关闭选单", () => {
    const fromStart = createInitialNavigationState();
    const startInspect = transitionNavigation(fromStart, {
      type: "OPEN_INSPECT",
      tab: "payloadViewer",
    }).state;
    expect(startInspect.screen).toBe("S3_Inspect");
    expect(startInspect.context.returnScreen).toBe("S1_Start");
    expect(
      transitionNavigation(startInspect, { type: "CLOSE_INSPECT" }).state.screen,
    ).toBe("S1_Start");
    expect(
      transitionNavigation(startInspect, { type: "ESC" }).state.screen,
    ).toBe("S1_Start");

    const fromConversation = transitionNavigation(fromStart, { type: "OPEN_THREAD" }).state;
    expect(fromConversation.screen).toBe("S2_Conversation");
    const convoInspect = transitionNavigation(fromConversation, {
      type: "OPEN_INSPECT",
    }).state;
    expect(convoInspect.context.returnScreen).toBe("S2_Conversation");
    expect(
      transitionNavigation(convoInspect, { type: "CLOSE_INSPECT" }).state.screen,
    ).toBe("S2_Conversation");
    expect(
      transitionNavigation(convoInspect, { type: "ESC" }).state.screen,
    ).toBe("S2_Conversation");

    const menuOpened = transitionNavigation(fromConversation, {
      type: "OPEN_DOCK_VIEW_MENU",
      edge: "left",
      paneIndex: 0,
    }).state;
    expect(menuOpened.context.dockViewMenu).toEqual({ edge: "left", paneIndex: 0 });
    const menuEscWhileRunning = transitionNavigation(
      transitionNavigation(menuOpened, { type: "SYNC_FLAGS", isRunning: true }).state,
      { type: "ESC" },
    );
    expect(menuEscWhileRunning.state.context.dockViewMenu).toBeNull();
    expect(menuEscWhileRunning.state.context.isRunning).toBe(true);
    expect(menuEscWhileRunning.effects).toEqual([]);
    const menuClosed = transitionNavigation(menuOpened, {
      type: "CLOSE_DOCK_VIEW_MENU",
    }).state;
    expect(menuClosed.context.dockViewMenu).toBeNull();

    const menuThenLayout = transitionNavigation(
      transitionNavigation(fromConversation, {
        type: "OPEN_DOCK_VIEW_MENU",
        edge: "left",
        paneIndex: 0,
      }).state,
      layout({ type: "TOGGLE_SLOT", edge: "left" }),
    ).state;
    expect(menuThenLayout.context.dockViewMenu).toBeNull();
    expect(menuThenLayout.context.docks.left.openIntent).toBe(true);
  });

  test("isRunning、滚动未读、Dock 槽指令与同栏 MOVE_VIEW 归约覆盖", () => {
    const running = transitionNavigation(
      createInitialNavigationState({ isRunning: true }),
      { type: "ESC" },
    );
    expect(running.effects).toEqual(["cancel_turn_and_pause_queue"]);
    expect(running.state.context.isRunning).toBe(true);
    expect(running.state.context.cancelling).toBe(true);

    const detached = transitionNavigation(createInitialNavigationState(), {
      type: "SCROLL_DETACH",
    }).state;
    expect(detached.context.isPinnedToBottom).toBe(false);
    const appended = transitionNavigation(detached, { type: "STREAM_APPEND" }).state;
    expect(appended.context.unreadStreamCount).toBe(1);
    const jumped = transitionNavigation(appended, { type: "JUMP_TO_BOTTOM" }).state;
    expect(jumped.context.isPinnedToBottom).toBe(true);
    expect(jumped.context.unreadStreamCount).toBe(0);

    let docksState = transitionNavigation(
      createInitialNavigationState(),
      layout({ type: "TOGGLE_SLOT", edge: "left" }),
    ).state;
    expect(docksState.context.docks.left.openIntent).toBe(true);
    expect(docksState.context.docks.left.open).toBe(true);
    docksState = transitionNavigation(
      docksState,
      layout({ type: "OPEN_SLOT", edge: "right" }),
    ).state;
    expect(docksState.context.docks.right.open).toBe(true);
    docksState = transitionNavigation(
      docksState,
      layout({ type: "MOVE_VIEW", view: "mcp", from: "left", to: "left", placement: "tabStrip" }),
    ).state;
    expect(primaryId(docksState, "left")).toBe("mcp");
    expectLayoutInvariants(docksState);
    docksState = transitionNavigation(
      docksState,
      layout({ type: "CLOSE_SLOT", edge: "left" }),
    ).state;
    expect(docksState.context.docks.left.openIntent).toBe(false);
    expect(docksState.context.docks.left.open).toBe(false);
    expectLayoutInvariants(docksState);
  });
});
