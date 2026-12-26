// ~keep
// 零依赖纯 TS 界面流转状态机（运行时 SSOT）：严禁引入 nsh 或第三方 npm 包，既由 store.ts 直接驱动，也可被 dev-only XState v5 MBT 直接导入穷举校验。

export type ScreenState = "S1_Start" | "S2_Conversation" | "S3_Inspect";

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
  | { type: "TOGGLE_DOCK"; edge: "left" | "right" }
  | { type: "SET_DOCK_WIDGET"; edge: "left" | "right"; widget: string }
  | { type: "SWAP_DOCKS" }
  | { type: "SCROLL_DETACH" }
  | { type: "STREAM_APPEND" }
  | { type: "JUMP_TO_BOTTOM" }
  | { type: "PUSH_TOAST" }
  | { type: "TOAST_TIMEOUT" }
  | { type: "RESIZE"; viewportClass: ViewportClass }
  | { type: "SWITCH_SURFACE"; surface: SurfaceKind }
  | { type: "SYNC_FLAGS"; isReadOnly?: boolean; hasDraft?: boolean; isRunning?: boolean; hasPendingDecision?: boolean };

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

export function supportsDocks(ctx: Pick<UiNavigationContext, "viewportClass">): boolean {
  return ctx.viewportClass === "wide";
}

export function canMutate(ctx: Pick<UiNavigationContext, "isReadOnly">): boolean {
  return !ctx.isReadOnly;
}

export function isTopTabsVisible(state: Pick<UiNavigationState, "screen">): boolean {
  return state.screen === "S3_Inspect";
}

export function createInitialNavigationState(
  overrides?: Partial<UiNavigationContext>,
): UiNavigationState {
  const viewportClass = overrides?.viewportClass ?? "wide";
  return {
    screen: "S1_Start",
    overlay: "none",
    toast: "idle",
    context: {
      surface: overrides?.surface ?? "tui",
      viewportClass,
      docks: overrides?.docks ?? {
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
      topTabsVisible: false,
    },
  };
}

function withContext(
  state: UiNavigationState,
  patch: Partial<UiNavigationContext>,
  next?: Partial<Pick<UiNavigationState, "screen" | "overlay" | "toast">>,
): UiNavigationState {
  const screen = next?.screen ?? state.screen;
  const overlay = next?.overlay ?? state.overlay;
  const toast = next?.toast ?? state.toast;
  return {
    screen,
    overlay,
    toast,
    context: {
      ...state.context,
      ...patch,
      topTabsVisible: screen === "S3_Inspect",
    },
  };
}

export function transitionNavigation(
  state: UiNavigationState,
  event: UiNavigationEvent,
): TransitionResult {
  const ctx = state.context;
  const effects: UiNavigationEffect[] = [];

  switch (event.type) {
    case "SUBMIT_PROMPT": {
      if (state.screen !== "S1_Start" || !canMutate(ctx)) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, { hasDraft: false }, { screen: "S2_Conversation" }),
        effects,
        changed: true,
      };
    }
    case "OPEN_THREAD": {
      if (state.screen === "S2_Conversation") {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, {}, { screen: "S2_Conversation" }),
        effects,
        changed: true,
      };
    }
    case "NEW_THREAD": {
      if (state.screen === "S1_Start" || !canMutate(ctx)) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(
          state,
          { isPinnedToBottom: true, unreadStreamCount: 0 },
          { screen: "S1_Start", overlay: "none" },
        ),
        effects,
        changed: true,
      };
    }
    case "FORK_THREAD": {
      if (state.screen !== "S2_Conversation" || !canMutate(ctx)) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, { isPinnedToBottom: true, unreadStreamCount: 0 }),
        effects,
        changed: true,
      };
    }
    case "OPEN_INSPECT": {
      const nextTab = event.tab ?? ctx.inspectTab;
      if (state.screen === "S3_Inspect" && nextTab === ctx.inspectTab) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(
          state,
          { inspectTab: nextTab },
          { screen: "S3_Inspect", overlay: "none" },
        ),
        effects,
        changed: true,
      };
    }
    case "SWITCH_INSPECT_TAB": {
      if (event.tab === ctx.inspectTab) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, { inspectTab: event.tab }),
        effects,
        changed: true,
      };
    }
    case "CLOSE_INSPECT": {
      if (state.screen !== "S3_Inspect") {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, {}, { screen: "S2_Conversation" }),
        effects,
        changed: true,
      };
    }
    case "OPEN_OVERLAY": {
      if (state.overlay === event.kind) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, {}, { overlay: event.kind }),
        effects,
        changed: true,
      };
    }
    case "CLOSE_OVERLAY": {
      if (state.overlay === "none") {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, {}, { overlay: "none" }),
        effects,
        changed: true,
      };
    }
    case "ESC": {
      if (state.overlay !== "none") {
        return {
          state: withContext(state, {}, { overlay: "none" }),
          effects,
          changed: true,
        };
      }
      if (ctx.hasDraft) {
        effects.push("clear_draft");
        return {
          state: withContext(state, { hasDraft: false }),
          effects,
          changed: true,
        };
      }
      if (ctx.isRunning) {
        effects.push("cancel_turn_and_pause_queue");
        return {
          state: withContext(state, { isRunning: false }),
          effects,
          changed: true,
        };
      }
      if (state.screen === "S3_Inspect") {
        return {
          state: withContext(state, {}, { screen: "S2_Conversation" }),
          effects,
          changed: true,
        };
      }
      if (state.toast === "visible") {
        return {
          state: withContext(state, {}, { toast: "idle" }),
          effects,
          changed: true,
        };
      }
      return { state, effects, changed: false };
    }
    case "TOGGLE_DOCK": {
      const slot = ctx.docks[event.edge];
      if (!slot.open && !supportsDocks(ctx)) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, {
          docks: {
            ...ctx.docks,
            [event.edge]: { ...slot, open: !slot.open },
          },
        }),
        effects,
        changed: true,
      };
    }
    case "SET_DOCK_WIDGET": {
      if (!event.widget) return { state, effects, changed: false };
      return {
        state: withContext(state, {
          docks: {
            ...ctx.docks,
            [event.edge]: { ...ctx.docks[event.edge], widget: event.widget },
          },
        }),
        effects,
        changed: true,
      };
    }
    case "SWAP_DOCKS": {
      return {
        state: withContext(state, {
          docks: {
            left: { ...ctx.docks.right },
            right: { ...ctx.docks.left },
          },
        }),
        effects,
        changed: true,
      };
    }
    case "SCROLL_DETACH": {
      if (!ctx.isPinnedToBottom) return { state, effects, changed: false };
      return {
        state: withContext(state, { isPinnedToBottom: false }),
        effects,
        changed: true,
      };
    }
    case "STREAM_APPEND": {
      if (ctx.isPinnedToBottom) return { state, effects, changed: false };
      return {
        state: withContext(state, { unreadStreamCount: ctx.unreadStreamCount + 1 }),
        effects,
        changed: true,
      };
    }
    case "JUMP_TO_BOTTOM": {
      if (ctx.isPinnedToBottom && ctx.unreadStreamCount === 0) {
        return { state, effects, changed: false };
      }
      return {
        state: withContext(state, { isPinnedToBottom: true, unreadStreamCount: 0 }),
        effects,
        changed: true,
      };
    }
    case "PUSH_TOAST": {
      if (state.toast === "visible") return { state, effects, changed: false };
      return {
        state: withContext(state, {}, { toast: "visible" }),
        effects,
        changed: true,
      };
    }
    case "TOAST_TIMEOUT": {
      if (state.toast === "idle") return { state, effects, changed: false };
      return {
        state: withContext(state, {}, { toast: "idle" }),
        effects,
        changed: true,
      };
    }
    case "RESIZE": {
      const wide = event.viewportClass === "wide";
      const nextDocks = wide
        ? ctx.docks
        : {
            left: { ...ctx.docks.left, open: false },
            right: { ...ctx.docks.right, open: false },
          };
      return {
        state: withContext(state, {
          viewportClass: event.viewportClass,
          diffLayout: wide ? "split" : "unified",
          docks: nextDocks,
        }),
        effects,
        changed: true,
      };
    }
    case "SWITCH_SURFACE": {
      if (ctx.surface === event.surface) return { state, effects, changed: false };
      return {
        state: withContext(state, { surface: event.surface }),
        effects,
        changed: true,
      };
    }
    case "SYNC_FLAGS": {
      return {
        state: withContext(state, {
          ...(event.isReadOnly !== undefined ? { isReadOnly: event.isReadOnly } : {}),
          ...(event.hasDraft !== undefined ? { hasDraft: event.hasDraft } : {}),
          ...(event.isRunning !== undefined ? { isRunning: event.isRunning } : {}),
          ...(event.hasPendingDecision !== undefined
            ? { hasPendingDecision: event.hasPendingDecision }
            : {}),
        }),
        effects,
        changed: true,
      };
    }
    default:
      return { state, effects, changed: false };
  }
}
