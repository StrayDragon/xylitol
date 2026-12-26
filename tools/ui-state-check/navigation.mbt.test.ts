// ~keep
// 模型驱动穷举校验（MBT）：用 xstate/graph 自动生成全可达状态最短路径，逐条重放到零依赖运行时 app/src/navigation.ts 断言 100% 状态等价。

import { describe, expect, test } from "bun:test";
import { getShortestPaths } from "xstate/graph";
import {
  createInitialNavigationState,
  transitionNavigation,
  type OverlayState,
  type UiNavigationEvent,
} from "../../app/src/navigation";
import { createFormalUiMachine, type FormalUiEvent } from "./ui-ux.machine";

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
  events: readonly FormalUiEvent[],
) {
  let state = createInitialNavigationState(initialOverrides);
  for (const event of events) {
    if (String(event.type).startsWith("xstate.")) continue;
    state = transitionNavigation(state, event as UiNavigationEvent).state;
  }
  return state;
}

describe("XState v5 xstate/graph MBT vs app/src/navigation.ts", () => {
  test("普通可写角色：图遍历全部可达 (screen, overlay, toast) 状态与运行时 100% 等价", () => {
    const machine = createFormalUiMachine({ isReadOnly: false, viewportClass: "wide" });
    const paths = getShortestPaths(machine, {
      events: [
        { type: "SUBMIT_PROMPT" },
        { type: "OPEN_THREAD" },
        { type: "NEW_THREAD" },
        { type: "OPEN_INSPECT", tab: "payloadViewer" },
        { type: "CLOSE_INSPECT" },
        ...OVERLAY_KINDS.map((kind): FormalUiEvent => ({ type: "OPEN_OVERLAY", kind })),
        { type: "PUSH_TOAST" },
        { type: "TOAST_TIMEOUT" },
        { type: "RESIZE", viewportClass: "narrow" },
        { type: "RESIZE", viewportClass: "wide" },
        { type: "TOGGLE_DOCK", edge: "left" },
        { type: "ESC" },
      ],
    });

    expect(paths.length).toBeGreaterThan(20);

    for (const path of paths) {
      const steps = path.steps.map((step) => step.event);
      const actual = replayEvents({ isReadOnly: false, viewportClass: "wide" }, steps);
      const expectedValue = path.state.value as {
        screen: string;
        overlay: string;
        toast: string;
      };

      expect(actual.screen).toBe(expectedValue.screen);
      expect(actual.overlay).toBe(expectedValue.overlay);
      expect(actual.toast).toBe(expectedValue.toast);
      expect(actual.context.topTabsVisible).toBe(path.state.context.topTabsVisible);
      expect(actual.context.diffLayout).toBe(path.state.context.diffLayout);
      expect(actual.context.docks.left.open).toBe(path.state.context.leftDockOpen);
    }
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

  test("只读 Viewer 角色严格拦截 SUBMIT_PROMPT 与 NEW_THREAD，但允许只读导航与 Inspect", () => {
    const machine = createFormalUiMachine({ isReadOnly: true });
    const paths = getShortestPaths(machine, {
      events: [
        { type: "SUBMIT_PROMPT" },
        { type: "OPEN_THREAD" },
        { type: "NEW_THREAD" },
        { type: "OPEN_INSPECT", tab: "compare" },
        { type: "CLOSE_INSPECT" },
      ],
    });
    for (const path of paths) {
      const steps = path.steps.map((step) => step.event);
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

  test("分级 ESC 优先级：Overlay > Draft > Running > Inspect > Toast", () => {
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
    expect(s5.state.toast).toBe("idle");
  });
});
