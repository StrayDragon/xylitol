// ~keep
// XState v5 纯转换子集界面流转状态机（唯一真源）：运行时与 dev-only xstate/graph MBT 消费完全同一份 machine，零双写、零 actor 实例。

import {
  and,
  assign,
  initialTransition,
  not,
  setup,
  stateIn,
  transition,
  type ExecutableActionObject,
  type PureMachineSnapshot,
  type PureStateMachine,
} from "./vendor/xstate";

export type ScreenState = "S1_Start" | "S2_Conversation" | "S3_Inspect";
export type HeaderMode = "hidden" | "minimal" | "inspectTabs";
export type DockEdge = "left" | "right";

export type OverlayState =
  | "none"
  | "completion"
  | "commandPalette"
  | "modelPicker"
  | "threadsAndMcp"
  | "editorModal"
  | "helpSheet"
  | "imageLightbox";

export type ToastState = "idle" | "visible";

export type InspectTab = "traceAndDiff" | "payloadViewer" | "compare";

export type DockWidget =
  | "threads"
  | "mcpSkills"
  | "inspectSummary"
  | "activeSurface"
  | "btwBranch";

export type SurfaceKind = "tui" | "webApp";

export type ViewportClass = "narrow" | "standard" | "wide";

export type DiffLayoutMode = "unified" | "split";

export interface DockSlotState {
  open: boolean;
  widget: string;
}

export interface DocksState {
  left: DockSlotState;
  right: DockSlotState;
}

export interface UiNavigationContext {
  surface: SurfaceKind;
  viewportClass: ViewportClass;
  viewportCols: number;
  docks: DocksState;
  inspectTab: InspectTab;
  isReadOnly: boolean;
  hasDraft: boolean;
  isRunning: boolean;
  hasPendingDecision: boolean;
  isPinnedToBottom: boolean;
  unreadStreamCount: number;
  diffLayout: DiffLayoutMode;
  topTabsVisible: boolean;
}

export interface UiNavigationState {
  screen: ScreenState;
  overlay: OverlayState;
  toast: ToastState;
  context: UiNavigationContext;
}

export type UiNavigationEffect =
  | "clear_draft"
  | "cancel_turn_and_pause_queue";

export type UiNavigationEvent =
  | { type: "SUBMIT_PROMPT" }
  | { type: "OPEN_THREAD" }
  | { type: "NEW_THREAD" }
  | { type: "FORK_THREAD" }
  | { type: "OPEN_INSPECT"; tab?: InspectTab }
  | { type: "SWITCH_INSPECT_TAB"; tab: InspectTab }
  | { type: "CLOSE_INSPECT" }
  | { type: "OPEN_OVERLAY"; kind: Exclude<OverlayState, "none"> }
  | { type: "CLOSE_OVERLAY" }
  | { type: "ESC" }
  | { type: "TOGGLE_DOCK"; edge: DockEdge }
  | { type: "CLOSE_DOCK"; edge: DockEdge }
  | { type: "MOVE_DOCK_PAGE"; fromEdge: DockEdge }
  | { type: "SET_DOCK_WIDGET"; edge: DockEdge; widget: string }
  | { type: "SCROLL_DETACH" }
  | { type: "STREAM_APPEND" }
  | { type: "JUMP_TO_BOTTOM" }
  | { type: "PUSH_TOAST" }
  | { type: "TOAST_TIMEOUT" }
  | { type: "RESIZE"; viewportClass: ViewportClass; cols?: number }
  | { type: "SWITCH_SURFACE"; surface: SurfaceKind }
  | {
      type: "SYNC_FLAGS";
      isReadOnly?: boolean;
      hasDraft?: boolean;
      isRunning?: boolean;
      hasPendingDecision?: boolean;
    };

export interface TransitionResult {
  state: UiNavigationState;
  effects: UiNavigationEffect[];
  changed: boolean;
}

export function viewportClassFromCols(cols: number): ViewportClass {
  if (cols < 80) return "narrow";
  if (cols >= 120) return "wide";
  return "standard";
}

export const DOCK_MIN_COLS = 86;

export function canShowDocks(
  ctx: Pick<UiNavigationContext, "viewportClass"> & { viewportCols?: number },
): boolean {
  const cols =
    ctx.viewportCols ??
    (ctx.viewportClass === "wide" ? 120 : ctx.viewportClass === "standard" ? 100 : 79);
  return cols >= DOCK_MIN_COLS;
}

export function headerModeFor(surface: SurfaceKind, screen: ScreenState): HeaderMode {
  if (screen === "S3_Inspect") return "inspectTabs";
  return surface === "tui" ? "hidden" : "minimal";
}

export function canMutate(ctx: Pick<UiNavigationContext, "isReadOnly">): boolean {
  return !ctx.isReadOnly;
}

function buildInitialContext(
  overrides?: Partial<UiNavigationContext>,
): UiNavigationContext {
  const viewportClass = overrides?.viewportClass ?? "wide";
  const viewportCols =
    overrides?.viewportCols ??
    (viewportClass === "narrow" ? 79 : viewportClass === "standard" ? 100 : 120);
  return {
    surface: overrides?.surface ?? "tui",
    viewportClass,
    viewportCols,
    docks: overrides?.docks
      ? {
          left: { ...overrides.docks.left },
          right: { ...overrides.docks.right },
        }
      : {
          left: { open: false, widget: "threads" },
          right: { open: false, widget: "inspectSummary" },
        },
    inspectTab: overrides?.inspectTab ?? "traceAndDiff",
    isReadOnly: overrides?.isReadOnly ?? false,
    hasDraft: overrides?.hasDraft ?? false,
    isRunning: overrides?.isRunning ?? false,
    hasPendingDecision: overrides?.hasPendingDecision ?? false,
    isPinnedToBottom: overrides?.isPinnedToBottom ?? true,
    unreadStreamCount: overrides?.unreadStreamCount ?? 0,
    diffLayout: overrides?.diffLayout ?? (viewportClass === "wide" ? "split" : "unified"),
    topTabsVisible: overrides?.topTabsVisible ?? false,
  };
}

const OVERLAY_KINDS: readonly Exclude<OverlayState, "none">[] = [
  "completion",
  "commandPalette",
  "modelPicker",
  "threadsAndMcp",
  "editorModal",
  "helpSheet",
  "imageLightbox",
];

// ~keep 与运行时和 xstate/graph MBT 共享的唯一 XState v5 并行状态机定义。
export function createUiNavigationMachine(
  overrides?: Partial<UiNavigationContext>,
): PureStateMachine<UiNavigationContext, UiNavigationEvent> {
  const initialContext = buildInitialContext(overrides);

  const openOverlayTransitions = OVERLAY_KINDS.map((kind) => ({
    guard: ({ event }: { event: Extract<UiNavigationEvent, { type: "OPEN_OVERLAY" }> }) =>
      event.kind === kind,
    target: `.${kind}`,
  }));

  const overlayStates: Record<
    string,
    {
      on?: {
        ESC?: string;
        CLOSE_OVERLAY?: string;
        OPEN_INSPECT?: string;
        NEW_THREAD?: { guard: "canMutate"; target: string };
        TOGGLE_DOCK?: { guard: "dockFallbackLeft"; target: string };
      };
    }
  > = {
    none: {
      on: {
        TOGGLE_DOCK: { guard: "dockFallbackLeft", target: "threadsAndMcp" },
      },
    },
  };
  for (const kind of OVERLAY_KINDS) {
    overlayStates[kind] = {
      on: {
        ESC: "none",
        CLOSE_OVERLAY: "none",
        OPEN_INSPECT: "none",
        NEW_THREAD: { guard: "canMutate", target: "none" },
      },
    };
  }

  return setup({
    types: {
      context: {} as UiNavigationContext,
      events: {} as UiNavigationEvent,
    },
    guards: {
      canMutate: ({ context }) => !context.isReadOnly,
      hasDraft: ({ context }) => context.hasDraft,
      isRunning: ({ context }) => context.isRunning,
      canShowDocks: ({ context }) => canShowDocks(context),
      dockFallbackLeft: ({ context, event }) =>
        event.type === "TOGGLE_DOCK" &&
        event.edge === "left" &&
        !canShowDocks(context),
      dockFallbackRight: ({ context, event }) =>
        event.type === "TOGGLE_DOCK" &&
        event.edge === "right" &&
        !canShowDocks(context),
      canMoveDockPage: ({ context, event }) =>
        event.type === "MOVE_DOCK_PAGE" && context.docks[event.fromEdge].open,
    },
    actions: {
      clear_draft: () => {},
      cancel_turn_and_pause_queue: () => {},
    },
  }).createMachine({
    id: "xylitolUi",
    type: "parallel",
    context: initialContext,
    on: {
      ESC: [
        {
          guard: and([stateIn({ overlay: "none" }), "hasDraft"]),
          actions: [assign({ hasDraft: false }), "clear_draft"],
        },
        {
          guard: and([stateIn({ overlay: "none" }), not("hasDraft"), "isRunning"]),
          actions: [assign({ isRunning: false }), "cancel_turn_and_pause_queue"],
        },
      ],
      SWITCH_INSPECT_TAB: {
        actions: assign({
          inspectTab: ({ context, event }) =>
            event.type === "SWITCH_INSPECT_TAB" ? event.tab : context.inspectTab,
        }),
      },
      TOGGLE_DOCK: {
        guard: and([stateIn({ overlay: "none" }), "canShowDocks"]),
        actions: assign({
          docks: ({ context, event }) => {
            if (event.type !== "TOGGLE_DOCK") return context.docks;
            const slot = context.docks[event.edge];
            return {
              ...context.docks,
              [event.edge]: { ...slot, open: !slot.open },
            };
          },
        }),
      },
      CLOSE_DOCK: {
        actions: assign({
          docks: ({ context, event }) => {
            if (event.type !== "CLOSE_DOCK") return context.docks;
            const slot = context.docks[event.edge];
            if (!slot.open) return context.docks;
            return { ...context.docks, [event.edge]: { ...slot, open: false } };
          },
        }),
      },
      MOVE_DOCK_PAGE: {
        guard: "canMoveDockPage",
        actions: assign({
          docks: ({ context, event }) => {
            if (event.type !== "MOVE_DOCK_PAGE") return context.docks;
            const from = context.docks[event.fromEdge];
            const toEdge: DockEdge = event.fromEdge === "left" ? "right" : "left";
            const to = context.docks[toEdge];
            if (!to.open) {
              return {
                ...context.docks,
                [event.fromEdge]: { ...from, open: false },
                [toEdge]: { ...to, open: true, widget: from.widget },
              };
            }
            return {
              ...context.docks,
              [event.fromEdge]: { ...from, widget: to.widget },
              [toEdge]: { ...to, widget: from.widget },
            };
          },
        }),
      },
      SET_DOCK_WIDGET: {
        guard: ({ event }) => event.type === "SET_DOCK_WIDGET" && event.widget.length > 0,
        actions: assign({
          docks: ({ context, event }) => {
            if (event.type !== "SET_DOCK_WIDGET") return context.docks;
            return {
              ...context.docks,
              [event.edge]: { ...context.docks[event.edge], widget: event.widget },
            };
          },
        }),
      },
      SCROLL_DETACH: {
        guard: ({ context }) => context.isPinnedToBottom,
        actions: assign({ isPinnedToBottom: false }),
      },
      STREAM_APPEND: {
        guard: ({ context }) => !context.isPinnedToBottom,
        actions: assign({
          unreadStreamCount: ({ context }) => context.unreadStreamCount + 1,
        }),
      },
      JUMP_TO_BOTTOM: {
        guard: ({ context }) => !context.isPinnedToBottom || context.unreadStreamCount > 0,
        actions: assign({ isPinnedToBottom: true, unreadStreamCount: 0 }),
      },
      RESIZE: {
        actions: assign(({ context, event }) => {
          if (event.type !== "RESIZE") return {};
          const wide = event.viewportClass === "wide";
          const cols =
            event.cols ??
            (event.viewportClass === "narrow"
              ? 79
              : event.viewportClass === "standard"
                ? 100
                : 120);
          return {
            viewportClass: event.viewportClass,
            viewportCols: cols,
            diffLayout: wide ? "split" : "unified",
            // ~keep 仅更新视口事实；Dock 可见性由 canShowDocks 派生，空间不足时仅隐藏并保留打开意图，空间恢复后按意图显示。
            docks: context.docks,
          };
        }),
      },
      SWITCH_SURFACE: {
        actions: assign({
          surface: ({ context, event }) =>
            event.type === "SWITCH_SURFACE" ? event.surface : context.surface,
        }),
      },
      SYNC_FLAGS: {
        actions: assign(({ event }) => {
          if (event.type !== "SYNC_FLAGS") return {};
          return {
            ...(event.isReadOnly !== undefined ? { isReadOnly: event.isReadOnly } : {}),
            ...(event.hasDraft !== undefined ? { hasDraft: event.hasDraft } : {}),
            ...(event.isRunning !== undefined ? { isRunning: event.isRunning } : {}),
            ...(event.hasPendingDecision !== undefined
              ? { hasPendingDecision: event.hasPendingDecision }
              : {}),
          };
        }),
      },
    },
    states: {
      screen: {
        initial: "S1_Start",
        states: {
          S1_Start: {
            on: {
              SUBMIT_PROMPT: {
                guard: "canMutate",
                target: "S2_Conversation",
                actions: assign({ hasDraft: false }),
              },
              OPEN_THREAD: "S2_Conversation",
              OPEN_INSPECT: {
                target: "S3_Inspect",
                actions: assign({
                  inspectTab: ({ context, event }) =>
                    event.type === "OPEN_INSPECT" && event.tab ? event.tab : context.inspectTab,
                }),
              },
              TOGGLE_DOCK: {
                guard: and([stateIn({ overlay: "none" }), "dockFallbackRight"]),
                target: "S3_Inspect",
              },
            },
          },
          S2_Conversation: {
            on: {
              NEW_THREAD: {
                guard: "canMutate",
                target: "S1_Start",
                actions: assign({ isPinnedToBottom: true, unreadStreamCount: 0 }),
              },
              FORK_THREAD: {
                guard: "canMutate",
                actions: assign({ isPinnedToBottom: true, unreadStreamCount: 0 }),
              },
              OPEN_INSPECT: {
                target: "S3_Inspect",
                actions: assign({
                  inspectTab: ({ context, event }) =>
                    event.type === "OPEN_INSPECT" && event.tab ? event.tab : context.inspectTab,
                }),
              },
              TOGGLE_DOCK: {
                guard: and([stateIn({ overlay: "none" }), "dockFallbackRight"]),
                target: "S3_Inspect",
              },
            },
          },
          S3_Inspect: {
            entry: assign({ topTabsVisible: true }),
            exit: assign({ topTabsVisible: false }),
            on: {
              NEW_THREAD: {
                guard: "canMutate",
                target: "S1_Start",
                actions: assign({ isPinnedToBottom: true, unreadStreamCount: 0 }),
              },
              OPEN_THREAD: "S2_Conversation",
              OPEN_INSPECT: {
                actions: assign({
                  inspectTab: ({ context, event }) =>
                    event.type === "OPEN_INSPECT" && event.tab ? event.tab : context.inspectTab,
                }),
              },
              CLOSE_INSPECT: "S2_Conversation",
              ESC: {
                guard: and([stateIn({ overlay: "none" }), not("hasDraft"), not("isRunning")]),
                target: "S2_Conversation",
              },
            },
          },
        },
      },
      overlay: {
        initial: "none",
        on: {
          OPEN_OVERLAY: openOverlayTransitions,
        },
        states: overlayStates,
      },
      toast: {
        initial: "idle",
        states: {
          idle: {
            on: {
              PUSH_TOAST: "visible",
            },
          },
          visible: {
            on: {
              TOAST_TIMEOUT: "idle",
              // ~keep 瞬态 Toast 只由超时或显式关闭退场，Esc 分级退栈不抢占取消与清草稿路径。
            },
          },
        },
      },
    },
  });
}

export const uiNavigationMachine = createUiNavigationMachine();

export function projectNavigationSnapshot(
  snapshot: PureMachineSnapshot<UiNavigationContext, UiNavigationEvent>,
): UiNavigationState {
  const value = snapshot.value as {
    screen: ScreenState;
    overlay: OverlayState;
    toast: ToastState;
  };
  const screen = value.screen;
  return {
    screen,
    overlay: value.overlay,
    toast: value.toast,
    context: {
      ...snapshot.context,
      docks: {
        left: { ...snapshot.context.docks.left },
        right: { ...snapshot.context.docks.right },
      },
      topTabsVisible: screen === "S3_Inspect",
    },
  };
}

export function isSameNavigationState(a: UiNavigationState, b: UiNavigationState): boolean {
  if (a.screen !== b.screen || a.overlay !== b.overlay || a.toast !== b.toast) return false;
  const ca = a.context;
  const cb = b.context;
  return (
    ca.surface === cb.surface &&
    ca.viewportClass === cb.viewportClass &&
    ca.viewportCols === cb.viewportCols &&
    ca.inspectTab === cb.inspectTab &&
    ca.isReadOnly === cb.isReadOnly &&
    ca.hasDraft === cb.hasDraft &&
    ca.isRunning === cb.isRunning &&
    ca.hasPendingDecision === cb.hasPendingDecision &&
    ca.isPinnedToBottom === cb.isPinnedToBottom &&
    ca.unreadStreamCount === cb.unreadStreamCount &&
    ca.diffLayout === cb.diffLayout &&
    ca.topTabsVisible === cb.topTabsVisible &&
    ca.docks.left.open === cb.docks.left.open &&
    ca.docks.left.widget === cb.docks.left.widget &&
    ca.docks.right.open === cb.docks.right.open &&
    ca.docks.right.widget === cb.docks.right.widget
  );
}

export function createInitialNavigationState(
  overrides?: Partial<UiNavigationContext>,
): UiNavigationState {
  const machine = overrides ? createUiNavigationMachine(overrides) : uiNavigationMachine;
  const [snap] = initialTransition(machine);
  return projectNavigationSnapshot(snap);
}

function hydrateSnapshotFromState(
  state: UiNavigationState,
): {
  machine: PureStateMachine<UiNavigationContext, UiNavigationEvent>;
  snapshot: PureMachineSnapshot<UiNavigationContext, UiNavigationEvent>;
} {
  const machine = createUiNavigationMachine(state.context);
  let [snap] = initialTransition(machine);
  if (state.screen === "S2_Conversation") {
    [snap] = transition(machine, snap, { type: "OPEN_THREAD" });
  } else if (state.screen === "S3_Inspect") {
    [snap] = transition(machine, snap, { type: "OPEN_INSPECT", tab: state.context.inspectTab });
  }
  if (state.overlay !== "none") {
    [snap] = transition(machine, snap, { type: "OPEN_OVERLAY", kind: state.overlay });
  }
  if (state.toast === "visible") {
    [snap] = transition(machine, snap, { type: "PUSH_TOAST" });
  }
  return { machine, snapshot: snap };
}

function extractNavEffects(actions: readonly ExecutableActionObject[]): UiNavigationEffect[] {
  const effects: UiNavigationEffect[] = [];
  for (const action of actions) {
    if (action.type === "clear_draft" || action.type === "cancel_turn_and_pause_queue") {
      effects.push(action.type);
    }
  }
  return effects;
}

export function transitionNavigation(
  state: UiNavigationState,
  event: UiNavigationEvent,
): TransitionResult {
  const { machine, snapshot } = hydrateSnapshotFromState(state);
  const [nextSnap, actions] = transition(machine, snapshot, event);
  const nextState = projectNavigationSnapshot(nextSnap);
  const effects = extractNavEffects(actions);
  const changed = !isSameNavigationState(state, nextState) || effects.length > 0;
  return {
    state: changed ? nextState : state,
    effects,
    changed,
  };
}
