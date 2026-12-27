// ~keep
// 单真源 XState v5 模型驱动穷举校验（MBT）：直接消费运行时 app/src/navigation.ts 导出的 createUiNavigationMachine，零双写镜像。

import { describe, expect, test } from "bun:test";
import { getShortestPaths } from "xstate/graph";
import {
  canShowDocks,
  createInitialNavigationState,
  createUiNavigationMachine,
  headerModeFor,
  transitionNavigation,
  type OverlayState,
  type UiNavigationEvent,
} from "../../app/src/navigation";

const OVERLAY_KINDS: Exclude<OverlayState, "none">[] = [
  "completion",
  "commandPalette",
  "modelPicker",
  "threadsAndMcp",
  "editorModal",
  "helpSheet",
  "imageLightbox",
];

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

describe("XState v5 single-source MBT on app/src/navigation.ts", () => {
  test("全可达状态图不变量验证与纯函数重放 100% 一致", () => {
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
        { type: "MOVE_DOCK_PAGE", fromEdge: "left" },
        { type: "MOVE_DOCK_PAGE", fromEdge: "right" },
        { type: "SET_DOCK_WIDGET", edge: "left", widget: "threads" },
        ...OVERLAY_KINDS.map((kind): UiNavigationEvent => ({ type: "OPEN_OVERLAY", kind })),
        { type: "PUSH_TOAST" },
        { type: "TOAST_TIMEOUT" },
        { type: "RESIZE", viewportClass: "narrow", cols: 79 },
        { type: "RESIZE", viewportClass: "standard", cols: 85 },
        { type: "RESIZE", viewportClass: "standard", cols: 100 },
        { type: "RESIZE", viewportClass: "wide", cols: 120 },
        { type: "TOGGLE_DOCK", edge: "left" },
        { type: "TOGGLE_DOCK", edge: "right" },
        { type: "ESC" },
      ],
    });

    expect(paths.length).toBeGreaterThan(20);

    for (const path of paths) {
      const steps = path.steps.map((step) => step.event as UiNavigationEvent);
      const actual = replayEvents({ isReadOnly: false, viewportClass: "wide" }, steps);
      const expectedValue = path.state.value as {
        screen: string;
        overlay: string;
        toast: string;
      };
      const ctx = path.state.context;

      // ~keep 校验结构不变量：顶栏仅在 S3_Inspect；窄屏不覆写 Dock 展开意图（由视图按宽度隐藏）；宽屏 Diff 用 split，其余 unified。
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
      expect(actual.context.docks.left.open).toBe(ctx.docks.left.open);
      expect(actual.context.docks.right.open).toBe(ctx.docks.right.open);
    }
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
    expect(left.state.context.topTabsVisible).toBe(false);

    const right = transitionNavigation(initial, { type: "TOGGLE_DOCK", edge: "right" });
    expect(right.state.screen).toBe("S3_Inspect");
    expect(right.state.context.docks.right.open).toBe(false);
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

  test("RESIZE 仅改变显示能力，CLOSE_DOCK 显式清除意图，Dock 两侧独立", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "right" }).state;
    expect(state.context.docks).toEqual({
      left: { open: true, widget: "threads" },
      right: { open: true, widget: "inspectSummary" },
    });

    const resized = transitionNavigation(state, {
      type: "RESIZE",
      viewportClass: "narrow",
      cols: 79,
    }).state;
    expect(resized.context.viewportCols).toBe(79);
    expect(resized.context.docks.left.open).toBe(true);
    expect(resized.context.docks.right.open).toBe(true);
    expect(canShowDocks(resized.context)).toBe(false);

    const fallback = transitionNavigation(resized, { type: "TOGGLE_DOCK", edge: "left" });
    expect(fallback.state.overlay).toBe("threadsAndMcp");
    expect(fallback.state.context.docks.left.open).toBe(true);

    const closed = transitionNavigation(state, { type: "CLOSE_DOCK", edge: "left" });
    expect(closed.state.context.docks.left.open).toBe(false);
    expect(closed.state.context.docks.right.open).toBe(true);
    expect(closed.state.overlay).toBe("none");
    const noop = transitionNavigation(closed.state, { type: "CLOSE_DOCK", edge: "left" });
    expect(noop.changed).toBe(false);

    const resizedAgain = transitionNavigation(resized, {
      type: "RESIZE",
      viewportClass: "wide",
      cols: 120,
    }).state;
    expect(resizedAgain.context.docks.left.open).toBe(true);
    expect(resizedAgain.context.docks.right.open).toBe(true);
  });

  test("MOVE_DOCK_PAGE 只移动当前页：目标关闭时承接，目标已开时交换当前页", () => {
    let state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, { type: "SET_DOCK_WIDGET", edge: "left", widget: "mcpSkills" }).state;
    let moved = transitionNavigation(state, { type: "MOVE_DOCK_PAGE", fromEdge: "left" }).state;
    expect(moved.context.docks.left.open).toBe(false);
    expect(moved.context.docks.left.widget).toBe("mcpSkills");
    expect(moved.context.docks.right).toEqual({ open: true, widget: "mcpSkills" });

    state = createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 });
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "left" }).state;
    state = transitionNavigation(state, { type: "TOGGLE_DOCK", edge: "right" }).state;
    moved = transitionNavigation(state, { type: "MOVE_DOCK_PAGE", fromEdge: "left" }).state;
    expect(moved.context.docks.left).toEqual({ open: true, widget: "inspectSummary" });
    expect(moved.context.docks.right).toEqual({ open: true, widget: "threads" });

    const closedSource = transitionNavigation(
      createInitialNavigationState({ viewportClass: "wide", viewportCols: 120 }),
      { type: "MOVE_DOCK_PAGE", fromEdge: "right" },
    );
    expect(closedSource.changed).toBe(false);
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

  test("分级 ESC 优先级：Overlay > Draft > Running > Inspect，Toast 不参与退栈", () => {
    let state = createInitialNavigationState({ hasDraft: true, isRunning: true });
    state = transitionNavigation(state, { type: "OPEN_INSPECT" }).state;
    state = transitionNavigation(state, { type: "PUSH_TOAST" }).state;
    state = transitionNavigation(state, { type: "OPEN_OVERLAY", kind: "helpSheet" }).state;

    const s1 = transitionNavigation(state, { type: "ESC" });
    expect(s1.state.overlay).toBe("none");

    const s2 = transitionNavigation(s1.state, { type: "ESC" });
    expect(s2.effects).toEqual(["clear_draft"]);
    expect(s2.state.context.hasDraft).toBe(false);

    const s3 = transitionNavigation(s2.state, { type: "ESC" });
    expect(s3.effects).toEqual(["cancel_turn_and_pause_queue"]);
    expect(s3.state.context.isRunning).toBe(false);

    const s4 = transitionNavigation(s3.state, { type: "ESC" });
    expect(s4.state.screen).toBe("S2_Conversation");

    const s5 = transitionNavigation(s4.state, { type: "ESC" });
    expect(s5.state.toast).toBe("visible");

    const timeout = transitionNavigation(s5.state, { type: "TOAST_TIMEOUT" });
    expect(timeout.state.toast).toBe("idle");
  });
});
