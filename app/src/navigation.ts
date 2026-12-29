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
import {
  docksEqual,
  normalizeDocks,
  reduceDockLayout,
  syncDockLayout,
  type DockEdge,
  type DockLayoutCommand,
  type DockSlot,
  type DocksState,
  type PaneGroup,
} from "./dockLayout";

export type {
  DockDragPayload,
  DockDropTarget,
  DockDropZone,
  DockEdge,
  DockLayoutCommand,
  DockPaneKey,
  DockSlot,
  DockView,
  DockViewId,
  DocksState,
  PaneGroup,
} from "./dockLayout";
export {
  DEFAULT_DOCK_VIEW_IDS,
  DOCK_PANE_KEYS,
  DOCK_DEFAULT_SPLIT_RATIO,
  DOCK_DEFAULT_WIDTH_COLS,
  DOCK_DEFAULT_WIDTH_RATIO,
  DOCK_MAX_WIDTH_COLS,
  DOCK_MIN_MAIN_COLS,
  DOCK_MIN_WIDTH_COLS,
  DOCK_SPLIT_RATIO_MAX,
  DOCK_SPLIT_RATIO_MIN,
  DOCK_WIDTH_RATIO_MAX,
  DOCK_WIDTH_RATIO_MIN,
  MAX_DOCK_PANES,
  clampDockSplitRatio,
  clampDockWidthCols,
  clampDockWidthRatio,
  createInitialDocks,
  dockWidthRatioForCols,
  isDockViewId,
  normalizePaneRatios,
  paneIndexForKey,
  resolveDockWidths,
  validateDockLayout,
} from "./dockLayout";

export type ScreenState = "S1_Start" | "S2_Conversation" | "S3_Inspect";
export type HeaderMode = "hidden" | "minimal" | "inspectTabs";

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

export type SurfaceKind = "tui" | "webApp";

export type ViewportClass = "narrow" | "standard" | "wide";

export type DiffLayoutMode = "unified" | "split";

export interface DockViewMenuState {
  readonly edge: DockEdge;
  readonly paneIndex: number;
}

export interface UiNavigationContext {
  surface: SurfaceKind;
  viewportClass: ViewportClass;
  viewportCols: number;
  docks: DocksState;
  dockViewMenu: DockViewMenuState | null;
  inspectTab: InspectTab;
  returnScreen: ScreenState;
  isReadOnly: boolean;
  isRunning: boolean;
  cancelling: boolean;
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

export type UiNavigationEffect = "cancel_turn_and_pause_queue";

export type UiNavigationEvent =
  | { type: "SUBMIT_PROMPT" }
  | { type: "OPEN_THREAD" }
  | { type: "NEW_THREAD" }
  | { type: "FORK_THREAD" }
  | { type: "OPEN_INSPECT"; tab?: InspectTab; returnTo?: ScreenState }
  | { type: "SWITCH_INSPECT_TAB"; tab: InspectTab }
  | { type: "CLOSE_INSPECT" }
  | { type: "RESTORE_DOCKS"; docks: DocksState }
  | { type: "OPEN_DOCK_VIEW_MENU"; edge: DockEdge; paneIndex: number }
  | { type: "CLOSE_DOCK_VIEW_MENU" }
  | { type: "OPEN_OVERLAY"; kind: Exclude<OverlayState, "none"> }
  | { type: "CLOSE_OVERLAY" }
  | { type: "ESC" }
  | { type: "TOGGLE_DOCK"; edge: DockEdge }
  | { type: "CLOSE_DOCK"; edge: DockEdge }
  | { type: "DOCK_LAYOUT"; command: DockLayoutCommand }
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
    isRunning?: boolean;
    cancelling?: boolean;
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
    // ~keep 初始可见性同样只由 openIntent && canShowDocks 派生；旧结构缺口由 normalizeDocks 补默认。
    docks: syncDockLayout(
      normalizeDocks(overrides?.docks),
      canShowDocks({ viewportClass, viewportCols }),
    ),
    dockViewMenu: overrides?.dockViewMenu ?? null,
    inspectTab: overrides?.inspectTab ?? "traceAndDiff",
    returnScreen: overrides?.returnScreen ?? "S2_Conversation",
    isReadOnly: overrides?.isReadOnly ?? false,
    isRunning: overrides?.isRunning ?? false,
    cancelling: overrides?.cancelling ?? false,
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
      isRunning: ({ context }) => context.isRunning,
      cancelling: ({ context }) => context.cancelling,
      hasDockViewMenu: ({ context }) => context.dockViewMenu !== null,
      returnToStart: ({ context }) => context.returnScreen === "S1_Start",
      canShowDocks: ({ context }) => canShowDocks(context),
      dockFallbackLeft: ({ context, event }) =>
        event.type === "TOGGLE_DOCK" &&
        event.edge === "left" &&
        !canShowDocks(context),
      dockFallbackRight: ({ context, event }) =>
        event.type === "TOGGLE_DOCK" &&
        event.edge === "right" &&
        !canShowDocks(context),
    },
    actions: {
      cancel_turn_and_pause_queue: () => {},
    },
  }).createMachine({
    id: "xylitolUi",
    type: "parallel",
    context: initialContext,
    on: {
      RESTORE_DOCKS: {
        actions: assign(({ context, event }) => {
          if (event.type !== "RESTORE_DOCKS") return {};
          return {
            docks: syncDockLayout(normalizeDocks(event.docks), canShowDocks(context)),
            dockViewMenu: null,
          };
        }),
      },
      OPEN_DOCK_VIEW_MENU: {
        actions: assign({
          dockViewMenu: ({ event }) =>
            event.type === "OPEN_DOCK_VIEW_MENU"
              ? { edge: event.edge, paneIndex: event.paneIndex }
              : null,
        }),
      },
      CLOSE_DOCK_VIEW_MENU: {
        actions: assign({ dockViewMenu: null as DockViewMenuState | null }),
      },
      ESC: [
        {
          guard: and([stateIn({ overlay: "none" }), "hasDockViewMenu"]),
          actions: assign({ dockViewMenu: null as DockViewMenuState | null }),
        },
        {
          guard: and([
            stateIn({ overlay: "none" }),
            not("hasDockViewMenu"),
            "isRunning",
          ]),
          actions: [assign({ cancelling: true }), "cancel_turn_and_pause_queue"],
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
        actions: assign(({ context, event }) => {
          if (event.type !== "TOGGLE_DOCK") return {};
          return {
            docks: reduceDockLayout(
              context.docks,
              { type: "TOGGLE_SLOT", edge: event.edge },
              canShowDocks(context),
            ).docks,
            dockViewMenu: null,
          };
        }),
      },
      CLOSE_DOCK: {
        actions: assign(({ context, event }) => {
          if (event.type !== "CLOSE_DOCK") return {};
          return {
            docks: reduceDockLayout(
              context.docks,
              { type: "CLOSE_SLOT", edge: event.edge },
              canShowDocks(context),
            ).docks,
            dockViewMenu: null,
          };
        }),
      },
      // ~keep 唯一布局入口：导航状态机、Store、命令面板、快捷键与拖拽落点都只消费同一份纯 reducer。
      DOCK_LAYOUT: {
        actions: assign(({ context, event }) => {
          if (event.type !== "DOCK_LAYOUT") return {};
          return {
            docks: reduceDockLayout(
              context.docks,
              event.command,
              canShowDocks(context),
            ).docks,
            dockViewMenu: null,
          };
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
          const nextViewport = { viewportClass: event.viewportClass, viewportCols: cols };
          return {
            viewportClass: event.viewportClass,
            viewportCols: cols,
            diffLayout: wide ? "split" : "unified",
            // ~keep 视口能力变化只同步 open；openIntent 与布局原样保留，空间恢复后按意图重新可见。
            docks: syncDockLayout(context.docks, canShowDocks(nextViewport)),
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
            ...(event.isRunning !== undefined ? { isRunning: event.isRunning } : {}),
            ...(event.cancelling !== undefined ? { cancelling: event.cancelling } : {}),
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
              },
              OPEN_THREAD: "S2_Conversation",
              OPEN_INSPECT: {
                target: "S3_Inspect",
                actions: assign({
                  inspectTab: ({ context, event }) =>
                    event.type === "OPEN_INSPECT" && event.tab ? event.tab : context.inspectTab,
                  returnScreen: ({ event }) =>
                    event.type === "OPEN_INSPECT" && event.returnTo
                      ? event.returnTo
                      : "S1_Start",
                }),
              },
              TOGGLE_DOCK: {
                guard: and([stateIn({ overlay: "none" }), "dockFallbackRight"]),
                target: "S3_Inspect",
                actions: assign({ returnScreen: "S1_Start" as ScreenState }),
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
                  returnScreen: ({ event }) =>
                    event.type === "OPEN_INSPECT" && event.returnTo
                      ? event.returnTo
                      : "S2_Conversation",
                }),
              },
              TOGGLE_DOCK: {
                guard: and([stateIn({ overlay: "none" }), "dockFallbackRight"]),
                target: "S3_Inspect",
                actions: assign({ returnScreen: "S2_Conversation" as ScreenState }),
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
              CLOSE_INSPECT: [
                { guard: "returnToStart", target: "S1_Start" },
                { target: "S2_Conversation" },
              ],
              ESC: [
                {
                  guard: and([
                    stateIn({ overlay: "none" }),
                    not("hasDockViewMenu"),
                    not("isRunning"),
                    not("cancelling"),
                    "returnToStart",
                  ]),
                  target: "S1_Start",
                },
                {
                  guard: and([
                    stateIn({ overlay: "none" }),
                    not("hasDockViewMenu"),
                    not("isRunning"),
                    not("cancelling"),
                  ]),
                  target: "S2_Conversation",
                },
              ],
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
              // ~keep Esc 分级退栈保留输入草稿，只负责关闭浮层、取消运行与 Inspect 返回；瞬态 Toast 仅由超时或显式关闭退场。
            },
          },
        },
      },
    },
  });
}

export const uiNavigationMachine = createUiNavigationMachine();

function clonePaneGroup(group: PaneGroup): PaneGroup {
  const panes = group.panes.map((view) => ({ id: view.id }));
  const views = group.views.map((view) => ({ id: view.id }));
  return {
    views,
    panes,
    paneRatios: [...group.paneRatios],
    primary: panes[0] ? { id: panes[0].id } : null,
    split: panes[1] ? { id: panes[1].id } : null,
  };
}

function cloneDockSlot(slot: DockSlot): DockSlot {
  return {
    open: slot.open,
    openIntent: slot.openIntent,
    widthRatio: slot.widthRatio,
    group: clonePaneGroup(slot.group),
  };
}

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
        left: cloneDockSlot(snapshot.context.docks.left),
        right: cloneDockSlot(snapshot.context.docks.right),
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
    ca.isRunning === cb.isRunning &&
    ca.cancelling === cb.cancelling &&
    ca.hasPendingDecision === cb.hasPendingDecision &&
    ca.isPinnedToBottom === cb.isPinnedToBottom &&
    ca.unreadStreamCount === cb.unreadStreamCount &&
    ca.diffLayout === cb.diffLayout &&
    ca.topTabsVisible === cb.topTabsVisible &&
    ca.returnScreen === cb.returnScreen &&
    ((ca.dockViewMenu === null && cb.dockViewMenu === null) ||
      (ca.dockViewMenu !== null &&
        cb.dockViewMenu !== null &&
        ca.dockViewMenu.edge === cb.dockViewMenu.edge &&
        ca.dockViewMenu.paneIndex === cb.dockViewMenu.paneIndex)) &&
    docksEqual(ca.docks, cb.docks)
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
    [snap] = transition(machine, snap, {
      type: "OPEN_INSPECT",
      tab: state.context.inspectTab,
      returnTo: state.context.returnScreen,
    });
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
    if (action.type === "cancel_turn_and_pause_queue") effects.push(action.type);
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
