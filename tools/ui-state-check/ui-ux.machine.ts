// ~keep
// Dev-only XState v5 规范状态机（可直接粘贴进 Stately Visualizer），用于经 xstate/graph 图遍历对 app/src/navigation.ts 做模型驱动穷举校验，严禁被 app/ 运行时导入。

import { assign, setup } from "xstate";
import type {
  InspectTab,
  OverlayState,
  ViewportClass,
} from "../../app/src/navigation";

export interface FormalUiContext {
  viewportClass: ViewportClass;
  inspectTab: InspectTab;
  isReadOnly: boolean;
  hasDraft: boolean;
  isRunning: boolean;
  leftDockOpen: boolean;
  rightDockOpen: boolean;
  topTabsVisible: boolean;
  diffLayout: "unified" | "split";
}

export type FormalUiEvent =
  | { type: "SUBMIT_PROMPT" }
  | { type: "OPEN_THREAD" }
  | { type: "NEW_THREAD" }
  | { type: "OPEN_INSPECT"; tab?: InspectTab }
  | { type: "CLOSE_INSPECT" }
  | { type: "OPEN_OVERLAY"; kind: Exclude<OverlayState, "none"> }
  | { type: "ESC" }
  | { type: "PUSH_TOAST" }
  | { type: "TOAST_TIMEOUT" }
  | { type: "RESIZE"; viewportClass: ViewportClass }
  | { type: "TOGGLE_DOCK"; edge: "left" | "right" };

export function createFormalUiMachine(initial?: Partial<FormalUiContext>) {
  const viewportClass = initial?.viewportClass ?? "wide";
  return setup({
    types: {
      context: {} as FormalUiContext,
      events: {} as FormalUiEvent,
    },
    guards: {
      canMutate: ({ context }) => !context.isReadOnly,
      supportsDocks: ({ context }) => context.viewportClass === "wide",
      hasDraft: ({ context }) => context.hasDraft,
      isRunning: ({ context }) => context.isRunning,
      noModalBlock: ({ context }) => !context.hasDraft && !context.isRunning,
    },
    actions: {
      setInspectTab: assign({
        inspectTab: ({ context, event }) =>
          event.type === "OPEN_INSPECT" && event.tab ? event.tab : context.inspectTab,
        topTabsVisible: () => true,
      }),
      hideTopTabs: assign({ topTabsVisible: () => false }),
      clearDraft: assign({ hasDraft: () => false }),
      stopRunning: assign({ isRunning: () => false }),
      applyResize: assign(({ context, event }) => {
        if (event.type !== "RESIZE") return {};
        const wide = event.viewportClass === "wide";
        return {
          viewportClass: event.viewportClass,
          diffLayout: wide ? ("split" as const) : ("unified" as const),
          leftDockOpen: wide ? context.leftDockOpen : false,
          rightDockOpen: wide ? context.rightDockOpen : false,
        };
      }),
      toggleDock: assign(({ context, event }) => {
        if (event.type !== "TOGGLE_DOCK") return {};
        if (event.edge === "left") {
          if (!context.leftDockOpen && context.viewportClass !== "wide") return {};
          return { leftDockOpen: !context.leftDockOpen };
        }
        if (!context.rightDockOpen && context.viewportClass !== "wide") return {};
        return { rightDockOpen: !context.rightDockOpen };
      }),
    },
  }).createMachine({
    id: "xylitolUiFormal",
    type: "parallel",
    context: {
      viewportClass,
      inspectTab: initial?.inspectTab ?? "traceAndDiff",
      isReadOnly: initial?.isReadOnly ?? false,
      hasDraft: initial?.hasDraft ?? false,
      isRunning: initial?.isRunning ?? false,
      leftDockOpen: false,
      rightDockOpen: false,
      topTabsVisible: false,
      diffLayout: viewportClass === "wide" ? "split" : "unified",
    },
    on: {
      RESIZE: { actions: "applyResize" },
      TOGGLE_DOCK: { actions: "toggleDock" },
    },
    states: {
      screen: {
        initial: "S1_Start",
        states: {
          S1_Start: {
            entry: "hideTopTabs",
            on: {
              SUBMIT_PROMPT: { guard: "canMutate", target: "S2_Conversation", actions: "clearDraft" },
              OPEN_THREAD: { target: "S2_Conversation" },
              OPEN_INSPECT: { target: "S3_Inspect", actions: "setInspectTab" },
            },
          },
          S2_Conversation: {
            entry: "hideTopTabs",
            on: {
              NEW_THREAD: { guard: "canMutate", target: "S1_Start" },
              OPEN_INSPECT: { target: "S3_Inspect", actions: "setInspectTab" },
            },
          },
          S3_Inspect: {
            on: {
              NEW_THREAD: { guard: "canMutate", target: "S1_Start", actions: "hideTopTabs" },
              CLOSE_INSPECT: { target: "S2_Conversation", actions: "hideTopTabs" },
              ESC: {
                guard: ({ context }) => !context.hasDraft && !context.isRunning,
                in: "#xylitolUiFormal.overlay.none",
                target: "S2_Conversation",
                actions: "hideTopTabs",
              },
            },
          },
        },
      },
      overlay: {
        initial: "none",
        states: {
          none: {
            on: {
              OPEN_OVERLAY: [
                { guard: ({ event }) => event.kind === "completion", target: "completion" },
                { guard: ({ event }) => event.kind === "commandPalette", target: "commandPalette" },
                { guard: ({ event }) => event.kind === "modelPicker", target: "modelPicker" },
                { guard: ({ event }) => event.kind === "threadsAndMcp", target: "threadsAndMcp" },
                { guard: ({ event }) => event.kind === "editorModal", target: "editorModal" },
                { guard: ({ event }) => event.kind === "helpSheet", target: "helpSheet" },
                { guard: ({ event }) => event.kind === "imageLightbox", target: "imageLightbox" },
              ],
            },
          },
          completion: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          commandPalette: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          modelPicker: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          threadsAndMcp: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          editorModal: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          helpSheet: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
          imageLightbox: { on: { ESC: "none", NEW_THREAD: { guard: "canMutate", target: "none" }, OPEN_INSPECT: "none" } },
        },
      },
      toast: {
        initial: "idle",
        states: {
          idle: { on: { PUSH_TOAST: "visible" } },
          visible: {
            on: {
              TOAST_TIMEOUT: "idle",
              ESC: [
                {
                  guard: ({ context }) => !context.hasDraft && !context.isRunning,
                  in: "#xylitolUiFormal.overlay.none",
                  target: "idle",
                  actions: [],
                },
              ],
            },
          },
        },
      },
    },
  });
}
