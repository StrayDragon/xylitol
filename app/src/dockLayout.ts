// ~keep
// Dock 布局纯状态层（Headless，零 UI 依赖）：Slot -> PaneGroup -> View 三层模型与统一布局指令 reducer。
//
// 长期不变面（拖拽演进只增加指令映射，不改这棵树）：
// - Slot：停靠槽，持有 openIntent（用户意图）与 open（当前能力下生效的可见性）以及 widthRatio。
// - PaneGroup：栏内面板组，持有 views（该栏拥有的 View 列表，单一归属）、primary / split 两个 View 与 splitRatio。
// - View：具体面板引用（注册表 id，展示元数据归 dockWidgets）。primary/split 必须属于 views，且互不相同。
// - 统一指令：TOGGLE_SLOT / OPEN_SLOT / CLOSE_SLOT / SET_ACTIVE_VIEW / OPEN_VIEW / MOVE_VIEW /
//   SPLIT_PANE / MERGE_PANE / SET_WIDTH_RATIO / SET_SPLIT_RATIO。GUI 鼠标拖拽、TUI 键盘与命令面板
//   都只映射到这些指令；落点解析 resolveDockDropCommand 也产出同一组指令。
//
// 可变面：文案、图标、手势、落点提示几何全部在 Feature View / ui 层。

export type DockEdge = "left" | "right";
export type DockPaneKey = "primary" | "split";

export type DockViewId =
  | "threads"
  | "mcp"
  | "btw"
  | "files"
  | "outline"
  | "tasks"
  | "logs"
  | "diffs"
  | "inspect"
  | "surface";

export const DOCK_VIEW_IDS: readonly DockViewId[] = Object.freeze([
  "threads",
  "mcp",
  "btw",
  "files",
  "outline",
  "tasks",
  "logs",
  "diffs",
  "inspect",
  "surface",
]);

export function isDockViewId(value: string): value is DockViewId {
  return (DOCK_VIEW_IDS as readonly string[]).includes(value);
}

export interface DockView {
  readonly id: DockViewId;
}

export interface PaneGroup {
  // ~keep 该栏拥有的全部 View（视图选单数据源，保持单一归属不变量）。
  readonly views: readonly DockView[];
  // ~keep 顶部（单栏时唯一）面板；空栏为 null。
  readonly primary: DockView | null;
  // ~keep 下方分屏面板；null 表示单面板模式。
  readonly split: DockView | null;
  // ~keep 上方面板占内容区比例，钳制在 [DOCK_SPLIT_RATIO_MIN, DOCK_SPLIT_RATIO_MAX]。
  readonly splitRatio: number;
}

export interface DockSlot {
  readonly open: boolean;
  readonly openIntent: boolean;
  readonly widthRatio: number;
  readonly group: PaneGroup;
}

export interface DocksState {
  readonly left: DockSlot;
  readonly right: DockSlot;
}

export const DEFAULT_DOCK_VIEW_IDS: Readonly<Record<DockEdge, readonly DockViewId[]>> =
  Object.freeze({
    left: Object.freeze([
      "threads",
      "mcp",
      "btw",
      "files",
      "outline",
      "tasks",
      "logs",
      "diffs",
    ] as const),
    right: Object.freeze(["inspect", "surface"] as const),
  });

export const DOCK_MIN_WIDTH_COLS = 20;
export const DOCK_MAX_WIDTH_COLS = 60;
export const DOCK_DEFAULT_WIDTH_COLS = 28;
export const DOCK_MIN_MAIN_COLS = 40;
export const DOCK_WIDTH_RATIO_MIN = DOCK_MIN_WIDTH_COLS / DOCK_MAX_WIDTH_COLS;
export const DOCK_WIDTH_RATIO_MAX = 1;
export const DOCK_DEFAULT_WIDTH_RATIO = DOCK_DEFAULT_WIDTH_COLS / DOCK_MAX_WIDTH_COLS;
export const DOCK_SPLIT_RATIO_MIN = 0.2;
export const DOCK_SPLIT_RATIO_MAX = 0.8;
export const DOCK_DEFAULT_SPLIT_RATIO = 0.5;

export function otherDockEdge(edge: DockEdge): DockEdge {
  return edge === "left" ? "right" : "left";
}

// ~keep 宽度钳制：按运行时可用列数护住对话主栏最小列数，不写死像素断点。
export function clampDockWidthCols(cols: number, viewportCols: number): number {
  const safeViewport =
    Number.isFinite(viewportCols) && viewportCols > 0 ? viewportCols : 120;
  const safeCols = Number.isFinite(cols) ? cols : DOCK_DEFAULT_WIDTH_COLS;
  const maxCols = Math.max(
    DOCK_MIN_WIDTH_COLS,
    Math.min(DOCK_MAX_WIDTH_COLS, safeViewport - DOCK_MIN_MAIN_COLS),
  );
  return Math.min(maxCols, Math.max(DOCK_MIN_WIDTH_COLS, Math.round(safeCols)));
}

export function clampDockWidthRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return DOCK_DEFAULT_WIDTH_RATIO;
  return Math.min(DOCK_WIDTH_RATIO_MAX, Math.max(DOCK_WIDTH_RATIO_MIN, ratio));
}

export function clampDockSplitRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return DOCK_DEFAULT_SPLIT_RATIO;
  return Math.min(DOCK_SPLIT_RATIO_MAX, Math.max(DOCK_SPLIT_RATIO_MIN, ratio));
}

// ~keep widthRatio 相对最大 Dock 宽度（DOCK_MAX_WIDTH_COLS）定义；解析时再按视口可用列数钳制。
export function dockWidthRatioForCols(cols: number, viewportCols: number): number {
  return clampDockWidthRatio(clampDockWidthCols(cols, viewportCols) / DOCK_MAX_WIDTH_COLS);
}

export interface ResolvedDockWidths {
  readonly left: number;
  readonly right: number;
}

// ~keep 两栏同时打开时在总可用宽度内按较大者优先回退，仍由纯函数护住主栏最小列数。
export function resolveDockWidths(docks: DocksState, viewportCols: number): ResolvedDockWidths {
  const colsFor = (slot: DockSlot): number =>
    clampDockWidthCols(
      Math.round(clampDockWidthRatio(slot.widthRatio) * DOCK_MAX_WIDTH_COLS),
      viewportCols,
    );
  let left = colsFor(docks.left);
  let right = colsFor(docks.right);
  if (!docks.left.open || !docks.right.open) return { left, right };
  const available = Math.max(0, viewportCols - DOCK_MIN_MAIN_COLS);
  let overflow = left + right - available;
  while (overflow > 0 && (left > DOCK_MIN_WIDTH_COLS || right > DOCK_MIN_WIDTH_COLS)) {
    if (left >= right && left > DOCK_MIN_WIDTH_COLS) left -= 1;
    else if (right > DOCK_MIN_WIDTH_COLS) right -= 1;
    else break;
    overflow -= 1;
  }
  return { left, right };
}

function viewOf(id: DockViewId): DockView {
  return { id };
}

function viewGroup(ids: readonly DockViewId[], splitRatio = DOCK_DEFAULT_SPLIT_RATIO): PaneGroup {
  const views = ids.map(viewOf);
  return { views, primary: views[0] ?? null, split: null, splitRatio };
}

export function initialDockSlot(edge: DockEdge): DockSlot {
  return {
    open: false,
    openIntent: false,
    widthRatio: DOCK_DEFAULT_WIDTH_RATIO,
    group: viewGroup(DEFAULT_DOCK_VIEW_IDS[edge]),
  };
}

export function createInitialDocks(): DocksState {
  return { left: initialDockSlot("left"), right: initialDockSlot("right") };
}

function sanitizeGroup(raw: unknown, fallback: PaneGroup): PaneGroup {
  const source =
    raw && typeof raw === "object" ? (raw as Record<string, unknown>) : null;
  const rawViews = Array.isArray(source?.views) ? source.views : null;
  const views: DockView[] = [];
  if (rawViews) {
    for (const item of rawViews) {
      const id =
        typeof item === "string"
          ? item
          : item && typeof item === "object" && typeof (item as { id?: unknown }).id === "string"
            ? ((item as { id: string }).id)
            : null;
      if (id && isDockViewId(id) && !views.some((view) => view.id === id)) {
        views.push({ id });
      }
    }
  } else {
    views.push(...fallback.views);
  }
  const viewIdOf = (value: unknown): DockViewId | null => {
    const id =
      typeof value === "string"
        ? value
        : value && typeof value === "object"
          ? (value as { id?: unknown }).id
          : null;
    return typeof id === "string" && views.some((view) => view.id === id)
      ? (id as DockViewId)
      : null;
  };
  const rawSplitRatio = source?.splitRatio;
  const splitRatio = clampDockSplitRatio(
    typeof rawSplitRatio === "number" ? rawSplitRatio : fallback.splitRatio,
  );
  const primaryId =
    viewIdOf(source?.primary) ?? views[0]?.id ?? null;
  const rawSplitId = viewIdOf(source?.split);
  const splitId =
    rawSplitId && rawSplitId !== primaryId ? rawSplitId : null;
  return {
    views,
    primary: primaryId ? { id: primaryId } : null,
    split: splitId ? { id: splitId } : null,
    splitRatio,
  };
}

function sanitizeSlot(
  raw: unknown,
  fallback: DockSlot,
): DockSlot {
  const source =
    raw && typeof raw === "object" ? (raw as Record<string, unknown>) : null;
  const openIntent =
    typeof source?.openIntent === "boolean"
      ? source.openIntent
      : typeof source?.open === "boolean"
        ? source.open
        : fallback.openIntent;
  const rawWidth = source?.widthRatio;
  const widthRatio = clampDockWidthRatio(
    typeof rawWidth === "number" ? rawWidth : fallback.widthRatio,
  );
  return {
    open: openIntent,
    openIntent,
    widthRatio,
    group: sanitizeGroup(source?.group, fallback.group),
  };
}

export function normalizeDocks(input?: Partial<DocksState>): DocksState {
  const base = createInitialDocks();
  const rawLeft = (input as { left?: unknown } | undefined)?.left;
  const rawRight = (input as { right?: unknown } | undefined)?.right;
  const left = sanitizeSlot(rawLeft, base.left);
  let right = sanitizeSlot(rawRight, base.right);
  const leftIds = new Set(left.group.views.map((view) => view.id));
  if (right.group.views.some((view) => leftIds.has(view.id))) {
    const views = right.group.views.filter((view) => !leftIds.has(view.id));
    const primaryId = right.group.primary && views.some((v) => v.id === right.group.primary?.id)
      ? right.group.primary.id
      : views[0]?.id ?? null;
    const splitId =
      right.group.split &&
      right.group.split.id !== primaryId &&
      views.some((v) => v.id === right.group.split?.id)
        ? right.group.split.id
        : null;
    right = {
      ...right,
      group: {
        views,
        primary: primaryId ? { id: primaryId } : null,
        split: splitId ? { id: splitId } : null,
        splitRatio: right.group.splitRatio,
      },
    };
  }
  return { left, right };
}

export function groupViewIds(group: PaneGroup): DockViewId[] {
  return group.views.map((view) => view.id);
}

export function paneView(group: PaneGroup, pane: DockPaneKey): DockView | null {
  return pane === "split" ? group.split : group.primary;
}

// ~keep 当前激活 View = primary（顶部/单栏面板）；跨栏移动、关闭定位都作用于它。
export function activeDockView(group: PaneGroup): DockViewId | null {
  return group.primary?.id ?? null;
}

export function nextSplitCandidate(group: PaneGroup): DockViewId | null {
  if (!group.primary) return null;
  const primaryId = group.primary.id;
  const splitId = group.split?.id ?? null;
  const candidate = group.views.find(
    (view) => view.id !== primaryId && view.id !== splitId,
  );
  return candidate?.id ?? null;
}

export function slotOwnsView(slot: DockSlot, viewId: DockViewId): boolean {
  return slot.group.views.some((view) => view.id === viewId);
}

export function openSlotWithDefaults(docks: DocksState, edge: DockEdge): DockSlot {
  const slot = docks[edge];
  if (slot.group.views.length > 0) return { ...slot, openIntent: true };
  const other = docks[otherDockEdge(edge)];
  const ownedByOther = new Set(other.group.views.map((view) => view.id));
  const ids = DEFAULT_DOCK_VIEW_IDS[edge].filter((id) => !ownedByOther.has(id));
  return {
    ...slot,
    openIntent: true,
    group: viewGroup(ids, slot.group.splitRatio),
  };
}

export type DockLayoutCommand =
  | { type: "TOGGLE_SLOT"; edge: DockEdge }
  | { type: "OPEN_SLOT"; edge: DockEdge }
  | { type: "CLOSE_SLOT"; edge: DockEdge }
  | { type: "SET_WIDTH_RATIO"; edge: DockEdge; ratio: number }
  | { type: "SET_SPLIT_RATIO"; edge: DockEdge; ratio: number }
  | { type: "SET_ACTIVE_VIEW"; edge: DockEdge; view: DockViewId; pane?: DockPaneKey }
  | { type: "OPEN_VIEW"; edge: DockEdge; view: DockViewId }
  | {
      type: "MOVE_VIEW";
      view: DockViewId;
      from: DockEdge;
      to: DockEdge;
      placement?: "tabStrip" | "upper" | "lower";
    }
  | { type: "SPLIT_PANE"; edge: DockEdge; view: DockViewId }
  | { type: "MERGE_PANE"; edge: DockEdge };

export type DockDropZone = "tabStrip" | "upper" | "lower" | "stageLeft" | "stageRight";

export interface DockDragPayload {
  readonly kind: "dock-view";
  readonly view: DockViewId;
  readonly from: DockEdge;
  readonly pane: DockPaneKey;
}

export interface DockDropTarget {
  readonly zone: DockDropZone;
  // ~keep 目标槽：tabStrip / upper / lower 必填；stageLeft / stageRight 由落点自身决定对应槽。
  readonly edge?: DockEdge;
}

export function parseDockDragPayload(value: unknown): DockDragPayload | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  if (raw.kind !== "dock-view") return null;
  if (typeof raw.view !== "string" || !isDockViewId(raw.view)) return null;
  if (raw.from !== "left" && raw.from !== "right") return null;
  if (raw.pane !== "primary" && raw.pane !== "split") return null;
  return { kind: "dock-view", view: raw.view, from: raw.from, pane: raw.pane };
}

export function resolveDockDropZone(
  y: number,
  height: number,
  headerHeight: number,
): "tabStrip" | "upper" | "lower" | null {
  if (!Number.isFinite(y) || !Number.isFinite(height) || height <= 0) return null;
  if (y < 0 || y > height) return null;
  const header = Math.max(0, Math.min(height, headerHeight));
  if (y <= header) return "tabStrip";
  const contentHeight = height - header;
  if (contentHeight <= 0) return null;
  return y < header + contentHeight / 2 ? "upper" : "lower";
}

// ~keep 主舞台外侧边缘带（各占 20% 宽度）：落入即自动打开对应侧 Slot 并停靠。
export const DOCK_STAGE_EDGE_RATIO = 0.2;

export function resolveStageDropZone(
  x: number,
  width: number,
): "stageLeft" | "stageRight" | null {
  if (!Number.isFinite(x) || !Number.isFinite(width) || width <= 0) return null;
  if (x < 0 || x > width) return null;
  if (x <= width * DOCK_STAGE_EDGE_RATIO) return "stageLeft";
  if (x >= width * (1 - DOCK_STAGE_EDGE_RATIO)) return "stageRight";
  return null;
}

function setSlot(docks: DocksState, edge: DockEdge, slot: DockSlot): DocksState {
  return edge === "left" ? { ...docks, left: slot } : { ...docks, right: slot };
}

function withGroup(slot: DockSlot, group: PaneGroup): DockSlot {
  return { ...slot, group };
}

function setPrimaryAndMaybeSwap(slot: DockSlot, viewId: DockViewId): DockSlot {
  const group = slot.group;
  const primary = group.primary;
  const split = group.split;
  if (primary?.id === viewId) return slot;
  if (split?.id === viewId) {
    // ~keep 选择当前分屏视图作为上方视图：交换两个面板，避免同一 View 同时占据上下两栏。
    return withGroup(slot, { ...group, primary: split, split: primary });
  }
  return withGroup(slot, { ...group, primary: viewOf(viewId) });
}

function setSplitView(slot: DockSlot, viewId: DockViewId): DockSlot {
  const group = slot.group;
  if (!group.split) return slot;
  if (group.split.id === viewId) return slot;
  if (group.primary?.id === viewId) {
    return withGroup(slot, { ...group, primary: group.split, split: group.primary });
  }
  return withGroup(slot, { ...group, split: viewOf(viewId) });
}

function removeViewFromSource(
  source: DockSlot,
  viewId: DockViewId,
): DockSlot {
  const group = source.group;
  const oldIndex = group.views.findIndex((view) => view.id === viewId);
  if (oldIndex < 0) return source;
  const remaining = group.views.filter((view) => view.id !== viewId);
  let primary = group.primary;
  let split = group.split;
  if (primary?.id === viewId) {
    if (split) {
      // ~keep 分屏中移走上方视图：下方视图自动升为单栏主视图。
      primary = split;
      split = null;
    } else {
      primary = remaining[Math.min(oldIndex, remaining.length - 1)] ?? null;
      split = null;
    }
  } else if (split?.id === viewId) {
    split = null;
  }
  if (remaining.length === 0) {
    // ~keep 源栏排空：关闭并清除打开意图。
    return {
      ...source,
      open: false,
      openIntent: false,
      group: { ...group, views: [], primary: null, split: null },
    };
  }
  return withGroup(source, { ...group, views: remaining, primary, split });
}

function applyMoveView(
  docks: DocksState,
  viewId: DockViewId,
  fromEdge: DockEdge,
  toEdge: DockEdge,
  placement: "tabStrip" | "upper" | "lower",
): DocksState {
  const source = docks[fromEdge];
  if (!slotOwnsView(source, viewId)) return docks;

  if (fromEdge === toEdge) {
    const slot = source;
    const group = slot.group;
    const primary = group.primary;
    const split = group.split;
    if (placement === "tabStrip") {
      if (primary?.id === viewId) return docks;
      if (split?.id === viewId) {
        // ~keep 拖入本栏顶部胶囊区：合并回单栏并设为当前视图。
        return setSlot(docks, fromEdge, withGroup(slot, { ...group, primary: split, split: null }));
      }
      return setSlot(docks, fromEdge, withGroup(slot, { ...group, primary: viewOf(viewId) }));
    }
    if (placement === "upper") {
      if (!primary || primary.id === viewId) return docks;
      if (split?.id === viewId) {
        return setSlot(docks, fromEdge, withGroup(slot, { ...group, primary: split, split: primary }));
      }
      return docks;
    }
    if (split?.id === viewId) return docks;
    if (primary?.id === viewId) {
      if (split) {
        return setSlot(docks, fromEdge, withGroup(slot, { ...group, primary: split, split: primary }));
      }
      const candidate = group.views.find((view) => view.id !== viewId);
      if (!candidate) return docks;
      return setSlot(
        docks,
        fromEdge,
        withGroup(slot, { ...group, primary: candidate, split: primary }),
      );
    }
    if (!primary) return docks;
    return setSlot(docks, fromEdge, withGroup(slot, { ...group, split: viewOf(viewId) }));
  }

  const other = source;
  const target = docks[toEdge];
  const moved = viewOf(viewId);
  const targetGroup = target.group;
  const targetViews = [moved, ...targetGroup.views.filter((view) => view.id !== viewId)];
  let nextTargetGroup: PaneGroup;
  if (placement === "upper") {
    if (targetGroup.primary) {
      nextTargetGroup = {
        ...targetGroup,
        views: targetViews,
        primary: moved,
        // ~keep 目标为单栏时原主视图下移成下半屏；已分屏时保留原下半屏，仅替换上半区。
        split: targetGroup.split ?? targetGroup.primary,
      };
    } else {
      nextTargetGroup = {
        ...targetGroup,
        views: targetViews,
        primary: moved,
        split: null,
      };
    }
  } else if (placement === "lower") {
    if (targetGroup.primary) {
      nextTargetGroup = {
        ...targetGroup,
        views: targetViews,
        primary: targetGroup.primary,
        split: moved,
      };
    } else {
      nextTargetGroup = {
        ...targetGroup,
        views: targetViews,
        primary: moved,
        split: null,
      };
    }
  } else {
    nextTargetGroup = {
      ...targetGroup,
      views: targetViews,
      primary: moved,
      split: targetGroup.split && targetGroup.split.id !== viewId ? targetGroup.split : null,
    };
  }
  const nextSource = removeViewFromSource(source, viewId);
  const nextTarget: DockSlot = {
    ...target,
    openIntent: true,
    group: nextTargetGroup,
  };
  return fromEdge === "left"
    ? { left: nextSource, right: nextTarget }
    : { left: nextTarget, right: nextSource };
}

function applyOpenView(docks: DocksState, edge: DockEdge, viewId: DockViewId): DocksState {
  const target = docks[edge];
  const owner: DockEdge | null = slotOwnsView(docks.left, viewId)
    ? "left"
    : slotOwnsView(docks.right, viewId)
      ? "right"
      : null;
  if (owner !== null && owner !== edge) {
    return applyMoveView(docks, viewId, owner, edge, "tabStrip");
  }
  if (owner === edge) {
    const activated = setPrimaryAndMaybeSwap(target, viewId);
    return setSlot(
      docks,
      edge,
      activated === target ? { ...target, openIntent: true } : { ...activated, openIntent: true },
    );
  }
  const group = target.group;
  const moved = viewOf(viewId);
  const views = [moved, ...group.views.filter((view) => view.id !== viewId)];
  return setSlot(docks, edge, {
    ...target,
    openIntent: true,
    group: {
      ...group,
      views,
      primary: moved,
      split: group.split && group.split.id !== viewId ? group.split : null,
    },
  });
}

function applyCommand(
  docks: DocksState,
  command: DockLayoutCommand,
): DocksState {
  switch (command.type) {
    case "TOGGLE_SLOT": {
      const slot = docks[command.edge];
      if (slot.openIntent) {
        return setSlot(docks, command.edge, {
          ...slot,
          openIntent: false,
          open: false,
        });
      }
      return setSlot(docks, command.edge, openSlotWithDefaults(docks, command.edge));
    }
    case "OPEN_SLOT": {
      const slot = docks[command.edge];
      if (slot.openIntent && slot.group.views.length > 0) return docks;
      return setSlot(docks, command.edge, openSlotWithDefaults(docks, command.edge));
    }
    case "CLOSE_SLOT": {
      const slot = docks[command.edge];
      if (!slot.openIntent && !slot.open) return docks;
      return setSlot(docks, command.edge, { ...slot, openIntent: false, open: false });
    }
    case "SET_WIDTH_RATIO": {
      const slot = docks[command.edge];
      const widthRatio = clampDockWidthRatio(command.ratio);
      if (slot.widthRatio === widthRatio) return docks;
      return setSlot(docks, command.edge, { ...slot, widthRatio });
    }
    case "SET_SPLIT_RATIO": {
      const slot = docks[command.edge];
      const splitRatio = clampDockSplitRatio(command.ratio);
      if (slot.group.splitRatio === splitRatio) return docks;
      return setSlot(docks, command.edge, {
        ...slot,
        group: { ...slot.group, splitRatio },
      });
    }
    case "SET_ACTIVE_VIEW": {
      const slot = docks[command.edge];
      if (!slotOwnsView(slot, command.view)) return docks;
      const pane = command.pane ?? "primary";
      const next = pane === "split" ? setSplitView(slot, command.view) : setPrimaryAndMaybeSwap(slot, command.view);
      if (next === slot) return docks;
      return setSlot(docks, command.edge, next);
    }
    case "OPEN_VIEW":
      return applyOpenView(docks, command.edge, command.view);
    case "MOVE_VIEW":
      return applyMoveView(
        docks,
        command.view,
        command.from,
        command.to,
        command.placement ?? "tabStrip",
      );
    case "SPLIT_PANE": {
      const slot = docks[command.edge];
      const group = slot.group;
      if (!group.primary) return docks;
      if (!slotOwnsView(slot, command.view)) return docks;
      if (command.view === group.primary.id) return docks;
      if (group.split?.id === command.view) return docks;
      return setSlot(docks, command.edge, withGroup(slot, { ...group, split: viewOf(command.view) }));
    }
    case "MERGE_PANE": {
      const slot = docks[command.edge];
      if (!slot.group.split) return docks;
      return setSlot(docks, command.edge, withGroup(slot, { ...slot.group, split: null }));
    }
    default:
      return docks;
  }
}

// ~keep 可见性唯一派生规则：open = openIntent && canShowDocks；空间不足只隐藏并保留意图，恢复可见后自动恢复。
function applyVisibility(docks: DocksState, canShow: boolean): DocksState {
  const withOpen = (slot: DockSlot): DockSlot => {
    const open = slot.openIntent && canShow;
    return slot.open === open ? slot : { ...slot, open };
  };
  const left = withOpen(docks.left);
  const right = withOpen(docks.right);
  return left === docks.left && right === docks.right ? docks : { left, right };
}

export function docksEqual(a: DocksState, b: DocksState): boolean {
  if (a === b) return true;
  const slotEqual = (x: DockSlot, y: DockSlot): boolean => {
    if (
      x.open !== y.open ||
      x.openIntent !== y.openIntent ||
      x.widthRatio !== y.widthRatio ||
      x.group.splitRatio !== y.group.splitRatio
    ) {
      return false;
    }
    const xg = x.group;
    const yg = y.group;
    if (xg.views.length !== yg.views.length) return false;
    if ((xg.primary?.id ?? null) !== (yg.primary?.id ?? null)) return false;
    if ((xg.split?.id ?? null) !== (yg.split?.id ?? null)) return false;
    for (let index = 0; index < xg.views.length; index += 1) {
      if (xg.views[index]?.id !== yg.views[index]?.id) return false;
    }
    return true;
  };
  return slotEqual(a.left, b.left) && slotEqual(a.right, b.right);
}

export interface DockLayoutResult {
  readonly docks: DocksState;
  readonly changed: boolean;
}

export function reduceDockLayout(
  docks: DocksState,
  command: DockLayoutCommand,
  canShow: boolean,
): DockLayoutResult {
  const next = applyVisibility(applyCommand(docks, command), canShow);
  return { docks: next, changed: !docksEqual(docks, next) };
}

// ~keep 视口能力变化（RESIZE）时同步 open，不触碰 openIntent 与布局。
export function syncDockLayout(docks: DocksState, canShow: boolean): DocksState {
  return applyVisibility(docks, canShow);
}

// ~keep 单一归属不变量校验：左右栏与栏内不重复拥有同一 View；primary/split 必属本栏且互异。
export function validateDockLayout(docks: DocksState): string[] {
  const errors: string[] = [];
  const seen = new Map<DockViewId, DockEdge>();
  const edges: DockEdge[] = ["left", "right"];
  for (const edge of edges) {
    const slot = docks[edge];
    const ids = new Set<DockViewId>();
    for (const view of slot.group.views) {
      if (ids.has(view.id)) errors.push(`${edge}: duplicate view in group: ${view.id}`);
      ids.add(view.id);
      const owner = seen.get(view.id);
      if (owner && owner !== edge) {
        errors.push(`view owned by both slots: ${view.id} (${owner}, ${edge})`);
      }
      seen.set(view.id, edge);
    }
    const group = slot.group;
    if ((group.primary === null) !== (group.views.length === 0)) {
      errors.push(`${edge}: primary null mismatch with empty views`);
    }
    if (group.primary && !ids.has(group.primary.id)) {
      errors.push(`${edge}: primary view not owned: ${group.primary.id}`);
    }
    if (group.split) {
      if (!ids.has(group.split.id)) {
        errors.push(`${edge}: split view not owned: ${group.split.id}`);
      }
      if (group.primary && group.split.id === group.primary.id) {
        errors.push(`${edge}: primary and split show the same view: ${group.split.id}`);
      }
    }
    if (group.splitRatio < DOCK_SPLIT_RATIO_MIN || group.splitRatio > DOCK_SPLIT_RATIO_MAX) {
      errors.push(`${edge}: splitRatio out of bounds: ${group.splitRatio}`);
    }
    if (slot.widthRatio < DOCK_WIDTH_RATIO_MIN || slot.widthRatio > DOCK_WIDTH_RATIO_MAX) {
      errors.push(`${edge}: widthRatio out of bounds: ${slot.widthRatio}`);
    }
    if (!slot.openIntent && slot.open) {
      errors.push(`${edge}: open without intent`);
    }
  }
  return errors;
}

// ~keep 落点解析到统一指令：tabStrip 合并进视图列表并设为当前；upper/lower 在该 Slot 内上下分屏；舞台边缘自动开槽。
export function resolveDockDropCommand(
  docks: DocksState,
  payload: DockDragPayload,
  target: DockDropTarget,
): DockLayoutCommand | null {
  if (!slotOwnsView(docks[payload.from], payload.view)) return null;
  if (target.zone === "stageLeft" || target.zone === "stageRight") {
    const edge: DockEdge = target.zone === "stageLeft" ? "left" : "right";
    if (payload.from === edge) return null;
    return {
      type: "MOVE_VIEW",
      view: payload.view,
      from: payload.from,
      to: edge,
      placement: "tabStrip",
    };
  }
  const edge = target.edge;
  if (!edge) return null;
  const placement = target.zone;
  if (payload.from === edge) {
    if (placement === "tabStrip" && payload.pane === "primary") return null;
    return {
      type: "MOVE_VIEW",
      view: payload.view,
      from: edge,
      to: edge,
      placement,
    };
  }
  return {
    type: "MOVE_VIEW",
    view: payload.view,
    from: payload.from,
    to: edge,
    placement,
  };
}
