// ~keep
// Dock 布局纯状态层（Headless，零 UI 依赖）：Slot -> PaneGroup -> View 三层模型与统一布局指令 reducer。
//
// 长期不变面（拖拽演进只增加指令映射，不改这棵树）：
// - Slot：停靠槽，持有 openIntent（用户意图）与 open（当前能力下生效的可见性）以及 widthRatio。
// - PaneGroup：栏内面板组，持有 views（该栏拥有的 View 列表，单一归属）、竖向分屏 panes（最多 MAX_DOCK_PANES 个）
//   与归一化 paneRatios（每段受最小比例钳制且总和为 1）；primary/split 是 panes 的派生兼容别名。
// - View：具体面板引用（注册表 id，展示元数据归 dockWidgets）。panes 必须属于 views 且互不相同。
// - 统一指令：TOGGLE_SLOT / OPEN_SLOT / CLOSE_SLOT / SET_ACTIVE_VIEW / OPEN_VIEW / MOVE_VIEW /
//   SPLIT_PANE / MERGE_PANE / CLOSE_PANE / SET_PANE_RATIOS / SET_SPLIT_RATIO / SET_WIDTH_RATIO。
//   GUI 鼠标拖拽、TUI 键盘与命令面板都只映射到这些指令；落点解析 resolveDockDropCommand 也产出同一组指令。
//
// 可变面：文案、图标、手势、落点提示几何全部在 Feature View / ui 层。

export type DockEdge = "left" | "right";
export type DockPaneKey = "primary" | "split" | "tertiary";

export const DOCK_PANE_KEYS: readonly DockPaneKey[] = Object.freeze([
  "primary",
  "split",
  "tertiary",
]);

export function paneIndexForKey(key: DockPaneKey | number | undefined): number {
  if (typeof key === "number") {
    return Number.isFinite(key) ? Math.max(0, Math.floor(key)) : 0;
  }
  if (key === "split") return 1;
  if (key === "tertiary") return 2;
  return 0;
}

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

export const MAX_DOCK_PANES = 3;

export interface PaneGroup {
  // ~keep 该栏拥有的全部 View（视图选单数据源，保持单一归属不变量）。
  readonly views: readonly DockView[];
  // ~keep 竖向分屏列表（1..MAX_DOCK_PANES）；空栏为 []，每个分屏互异且属于 views。
  readonly panes: readonly DockView[];
  // ~keep 与 panes 等长的归一化高度比例，每段钳制在 [DOCK_SPLIT_RATIO_MIN, DOCK_SPLIT_RATIO_MAX] 且总和为 1。
  readonly paneRatios: readonly number[];
  // ~keep panes[0] 的派生兼容别名（App.tsx 等既有调用方读取主视图）。
  readonly primary: DockView | null;
  // ~keep panes[1] 的派生兼容别名；单分屏为 null。
  readonly split: DockView | null;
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
export const DOCK_RATIO_EPSILON = 1e-6;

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

// ~keep 归一化分段比例：先按权重归一，再逐轮钳制到 [min,max] 并把差值按剩余容量分摊，最终总和恒为 1。
export function normalizePaneRatios(raw: readonly number[], count: number): number[] {
  const n = Math.max(0, Math.floor(Number.isFinite(count) ? count : 0));
  if (n === 0) return [];
  if (n === 1) return [1];
  const min = DOCK_SPLIT_RATIO_MIN;
  const max = DOCK_SPLIT_RATIO_MAX;
  let values = Array.from({ length: n }, (_, index) => {
    const value = raw[index];
    return typeof value === "number" && Number.isFinite(value) && value > 0 ? value : 1;
  });
  const initialTotal = values.reduce((sum, value) => sum + value, 0);
  values = values.map((value) => value / (initialTotal > 0 ? initialTotal : n));
  for (let iteration = 0; iteration < 6; iteration += 1) {
    values = values.map((value) => Math.min(max, Math.max(min, value)));
    const total = values.reduce((sum, value) => sum + value, 0);
    const diff = 1 - total;
    if (Math.abs(diff) <= 1e-9) break;
    if (diff > 0) {
      const capacities = values.map((value) => Math.max(0, max - value));
      const capacityTotal = capacities.reduce((sum, value) => sum + value, 0);
      if (capacityTotal <= 0) break;
      values = values.map(
        (value, index) => value + (diff * capacities[index]!) / capacityTotal,
      );
    } else {
      const capacities = values.map((value) => Math.max(0, value - min));
      const capacityTotal = capacities.reduce((sum, value) => sum + value, 0);
      if (capacityTotal <= 0) break;
      values = values.map(
        (value, index) => value + (diff * capacities[index]!) / capacityTotal,
      );
    }
  }
  return values;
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

// ~keep 唯一 PaneGroup 构造口：过滤非法/重复/超限分屏，缺失时回退首视图，并同步派生 primary/split。
function makeGroup(
  views: readonly DockView[],
  panes: readonly DockView[],
  ratios: readonly number[],
): PaneGroup {
  if (views.length === 0) {
    return {
      views: [],
      panes: [],
      paneRatios: [],
      primary: null,
      split: null,
    };
  }
  const owned = new Set(views.map((view) => view.id));
  const accepted: DockView[] = [];
  for (const pane of panes) {
    if (accepted.length >= MAX_DOCK_PANES) break;
    if (!owned.has(pane.id)) continue;
    if (accepted.some((item) => item.id === pane.id)) continue;
    accepted.push(viewOf(pane.id));
  }
  if (accepted.length === 0) accepted.push(viewOf(views[0]!.id));
  const paneRatios = normalizePaneRatios(ratios, accepted.length);
  return {
    views,
    panes: accepted,
    paneRatios,
    primary: accepted[0] ?? null,
    split: accepted[1] ?? null,
  };
}

function viewGroup(ids: readonly DockViewId[]): PaneGroup {
  const views = ids.map(viewOf);
  const panes = views.length > 0 ? [viewOf(views[0]!.id)] : [];
  return makeGroup(views, panes, [1]);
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
  if (views.length === 0) return makeGroup([], [], []);
  const owned = new Set(views.map((view) => view.id));
  const viewIdOf = (value: unknown): DockViewId | null => {
    const id =
      typeof value === "string"
        ? value
        : value && typeof value === "object"
          ? (value as { id?: unknown }).id
          : null;
    return typeof id === "string" && owned.has(id as DockViewId)
      ? (id as DockViewId)
      : null;
  };
  const rawPanes = Array.isArray(source?.panes) ? source.panes : null;
  const hasPanesArray = rawPanes !== null;
  let paneIds: DockViewId[] = [];
  if (hasPanesArray) {
    for (const item of rawPanes!) {
      const id = viewIdOf(item);
      if (id && !paneIds.includes(id)) paneIds.push(id);
    }
  }
  // ~keep 旧持久化 { primary, split, splitRatio } 无损迁移：映射为 panes 与归一化 paneRatios。
  const legacyPrimary = viewIdOf(source?.primary);
  const legacySplitRaw = viewIdOf(source?.split);
  const legacySplit =
    legacySplitRaw && legacySplitRaw !== legacyPrimary ? legacySplitRaw : null;
  if (!hasPanesArray || (paneIds.length === 0 && !hasPanesArray)) {
    const primaryId = legacyPrimary ?? views[0]!.id;
    paneIds = legacySplit ? [primaryId, legacySplit] : [primaryId];
  }
  if (paneIds.length === 0) paneIds = [views[0]!.id];
  paneIds = paneIds.slice(0, MAX_DOCK_PANES);
  const panes = paneIds.map(viewOf);
  let rawRatios: number[];
  if (hasPanesArray && Array.isArray(source?.paneRatios)) {
    rawRatios = source!.paneRatios as number[];
  } else {
    const legacyRatio = clampDockSplitRatio(
      typeof source?.splitRatio === "number"
        ? (source!.splitRatio as number)
        : DOCK_DEFAULT_SPLIT_RATIO,
    );
    if (panes.length === 1) rawRatios = [1];
    else if (panes.length === 2) rawRatios = [legacyRatio, 1 - legacyRatio];
    else rawRatios = [legacyRatio, ...panes.slice(1).map(() => (1 - legacyRatio) / 2)];
  }
  return makeGroup(views, panes, rawRatios);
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
    const keptPanes = right.group.panes.filter(
      (pane) => !leftIds.has(pane.id) && views.some((view) => view.id === pane.id),
    );
    const ratios = keptPanes.map((pane) => {
      const index = right.group.panes.findIndex((item) => item.id === pane.id);
      return index >= 0 ? right.group.paneRatios[index] ?? 1 : 1;
    });
    right = {
      ...right,
      group: makeGroup(views, keptPanes, ratios),
    };
  }
  return { left, right };
}

export function groupViewIds(group: PaneGroup): DockViewId[] {
  return group.views.map((view) => view.id);
}

export function paneAtIndex(group: PaneGroup, index: number): DockView | null {
  return group.panes[index] ?? null;
}

export function paneView(group: PaneGroup, pane: DockPaneKey): DockView | null {
  return paneAtIndex(group, paneIndexForKey(pane));
}

// ~keep 当前激活 View = 顶部/主分屏（panes[0]）；跨栏移动、关闭定位都作用于它。
export function activeDockView(group: PaneGroup): DockViewId | null {
  return group.panes[0]?.id ?? null;
}

export function nextSplitCandidate(group: PaneGroup): DockViewId | null {
  if (group.panes.length >= MAX_DOCK_PANES) return null;
  const shown = new Set(group.panes.map((pane) => pane.id));
  const candidate = group.views.find((view) => !shown.has(view.id));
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
    group: viewGroup(ids),
  };
}

export type DockLayoutCommand =
  | { type: "TOGGLE_SLOT"; edge: DockEdge }
  | { type: "OPEN_SLOT"; edge: DockEdge }
  | { type: "CLOSE_SLOT"; edge: DockEdge }
  | { type: "SET_WIDTH_RATIO"; edge: DockEdge; ratio: number }
  | { type: "SET_SPLIT_RATIO"; edge: DockEdge; ratio: number }
  | { type: "SET_PANE_RATIOS"; edge: DockEdge; ratios: readonly number[] }
  | {
      type: "SET_ACTIVE_VIEW";
      edge: DockEdge;
      view: DockViewId;
      pane?: DockPaneKey;
      paneIndex?: number;
    }
  | { type: "OPEN_VIEW"; edge: DockEdge; view: DockViewId }
  | {
      type: "MOVE_VIEW";
      view: DockViewId;
      from: DockEdge;
      to: DockEdge;
      placement?: "tabStrip" | "upper" | "lower";
    }
  | { type: "SPLIT_PANE"; edge: DockEdge; view: DockViewId }
  | { type: "MERGE_PANE"; edge: DockEdge }
  | { type: "CLOSE_PANE"; edge: DockEdge; paneIndex: number };

export type DockDropZone = "tabStrip" | "upper" | "lower" | "stageLeft" | "stageRight";

export interface DockDragPayload {
  readonly kind: "dock-view";
  readonly view: DockViewId;
  readonly from: DockEdge;
  readonly paneIndex: number;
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
  let paneIndex: number | null = null;
  if (typeof raw.paneIndex === "number" && Number.isInteger(raw.paneIndex) && raw.paneIndex >= 0) {
    paneIndex = raw.paneIndex;
  } else if (raw.pane === "primary" || raw.pane === "split" || raw.pane === "tertiary") {
    paneIndex = paneIndexForKey(raw.pane);
  }
  if (paneIndex === null || paneIndex >= MAX_DOCK_PANES) return null;
  return { kind: "dock-view", view: raw.view, from: raw.from, paneIndex };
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

function setActivePaneView(slot: DockSlot, viewId: DockViewId, paneIndex: number): DockSlot {
  const group = slot.group;
  if (paneIndex < 0 || paneIndex >= group.panes.length) return slot;
  if (!group.views.some((view) => view.id === viewId)) return slot;
  if (group.panes[paneIndex]?.id === viewId) return slot;
  const existingIndex = group.panes.findIndex((pane) => pane.id === viewId);
  let panes: DockView[];
  if (existingIndex >= 0) {
    // ~keep 选择已在其他分屏显示的视图：交换两个分屏，避免同一 View 同时占据多个分屏。
    panes = group.panes.map((pane) => viewOf(pane.id));
    const target = panes[paneIndex]!;
    panes[paneIndex] = panes[existingIndex]!;
    panes[existingIndex] = target;
  } else {
    panes = group.panes.map((pane, index) =>
      index === paneIndex ? viewOf(viewId) : viewOf(pane.id),
    );
  }
  return withGroup(slot, makeGroup(group.views, panes, group.paneRatios));
}

function removePaneAt(
  group: PaneGroup,
  index: number,
): { panes: DockView[]; ratios: number[] } {
  const panes = group.panes.filter((_, paneIndex) => paneIndex !== index);
  const ratios = group.paneRatios.filter((_, paneIndex) => paneIndex !== index);
  return { panes, ratios };
}

function removeViewFromSource(
  source: DockSlot,
  viewId: DockViewId,
): DockSlot {
  const group = source.group;
  const oldIndex = group.views.findIndex((view) => view.id === viewId);
  if (oldIndex < 0) return source;
  const remaining = group.views.filter((view) => view.id !== viewId);
  if (remaining.length === 0) {
    // ~keep 源栏排空：关闭并清除打开意图。
    return {
      ...source,
      open: false,
      openIntent: false,
      group: makeGroup([], [], []),
    };
  }
  const paneIndex = group.panes.findIndex((pane) => pane.id === viewId);
  if (paneIndex < 0) {
    return withGroup(source, makeGroup(remaining, group.panes, group.paneRatios));
  }
  const { panes, ratios } = removePaneAt(group, paneIndex);
  if (panes.length > 0) {
    return withGroup(source, makeGroup(remaining, panes, ratios));
  }
  const adjacent = remaining[Math.min(oldIndex, remaining.length - 1)] ?? remaining[0]!;
  return withGroup(source, makeGroup(remaining, [adjacent], [1]));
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
    const paneIndex = group.panes.findIndex((pane) => pane.id === viewId);
    const targetIndex =
      placement === "tabStrip" ? 0 : placement === "upper" ? 0 : group.panes.length - 1;
    if (placement === "tabStrip") {
      if (paneIndex === 0) return docks;
      if (paneIndex > 0) {
        const { panes, ratios } = removePaneAt(group, paneIndex);
        const nextPanes = [viewOf(viewId), ...panes.slice(1)];
        const nextRatios = ratios.length > 0 ? ratios : [1];
        return setSlot(
          docks,
          fromEdge,
          withGroup(slot, makeGroup(group.views, nextPanes, nextRatios)),
        );
      }
      if (group.panes.length === 0) {
        return setSlot(
          docks,
          fromEdge,
          withGroup(slot, makeGroup(group.views, [viewOf(viewId)], [1])),
        );
      }
      return setSlot(
        docks,
        fromEdge,
        withGroup(
          slot,
          makeGroup(
            group.views,
            [viewOf(viewId), ...group.panes.slice(1)],
            group.paneRatios,
          ),
        ),
      );
    }
    if (placement === "upper") {
      if (group.panes.length === 0) {
        return setSlot(
          docks,
          fromEdge,
          withGroup(slot, makeGroup(group.views, [viewOf(viewId)], [1])),
        );
      }
      if (paneIndex === 0) return docks;
      if (paneIndex > 0) {
        const panes = group.panes.map((pane) => viewOf(pane.id));
        const top = panes[0]!;
        panes[0] = panes[paneIndex]!;
        panes[paneIndex] = top;
        return setSlot(
          docks,
          fromEdge,
          withGroup(slot, makeGroup(group.views, panes, group.paneRatios)),
        );
      }
      const panes = group.panes.map((pane, index) =>
        index === 0 ? viewOf(viewId) : viewOf(pane.id),
      );
      return setSlot(
        docks,
        fromEdge,
        withGroup(slot, makeGroup(group.views, panes, group.paneRatios)),
      );
    }
    // ~keep
    // lower
    if (paneIndex === targetIndex) {
      if (group.panes.length === 1 && paneIndex === 0) {
        const candidate = nextSplitCandidate(group);
        if (candidate === null) return docks;
        return setSlot(
          docks,
          fromEdge,
          withGroup(slot, makeGroup(group.views, [viewOf(candidate), viewOf(viewId)], [1, 1])),
        );
      }
      return docks;
    }
    if (paneIndex >= 0) {
      const panes = group.panes.map((pane) => viewOf(pane.id));
      const bottom = panes[targetIndex]!;
      panes[targetIndex] = panes[paneIndex]!;
      panes[paneIndex] = bottom;
      return setSlot(
        docks,
        fromEdge,
        withGroup(slot, makeGroup(group.views, panes, group.paneRatios)),
      );
    }
    if (group.panes.length < MAX_DOCK_PANES) {
      return setSlot(
        docks,
        fromEdge,
        withGroup(
          slot,
          makeGroup(
            group.views,
            [...group.panes, viewOf(viewId)],
            [...group.paneRatios, 1],
          ),
        ),
      );
    }
    const panes = group.panes.map((pane, index) =>
      index === group.panes.length - 1 ? viewOf(viewId) : viewOf(pane.id),
    );
    return setSlot(
      docks,
      fromEdge,
      withGroup(slot, makeGroup(group.views, panes, group.paneRatios)),
    );
  }

  const target = docks[toEdge];
  const moved = viewOf(viewId);
  const targetGroup = target.group;
  const targetViews = [moved, ...targetGroup.views.filter((view) => view.id !== viewId)];
  let nextPanes: readonly DockView[];
  let nextRatios: readonly number[];
  if (placement === "tabStrip") {
    nextPanes =
      targetGroup.panes.length === 0
        ? [moved]
        : [moved, ...targetGroup.panes.slice(1).map((pane) => viewOf(pane.id))];
    nextRatios = targetGroup.panes.length === 0 ? [1] : targetGroup.paneRatios;
  } else if (placement === "upper") {
    if (targetGroup.panes.length === 0) {
      nextPanes = [moved];
      nextRatios = [1];
    } else if (targetGroup.panes.length === 1) {
      nextPanes = [moved, viewOf(targetGroup.panes[0]!.id)];
      nextRatios = [1, 1];
    } else {
      nextPanes = [moved, ...targetGroup.panes.slice(1).map((pane) => viewOf(pane.id))];
      nextRatios = targetGroup.paneRatios;
    }
  } else {
    if (targetGroup.panes.length === 0) {
      nextPanes = [moved];
      nextRatios = [1];
    } else if (targetGroup.panes.length === 1) {
      nextPanes = [viewOf(targetGroup.panes[0]!.id), moved];
      nextRatios = [1, 1];
    } else if (targetGroup.panes.length === 2) {
      nextPanes = [
        viewOf(targetGroup.panes[0]!.id),
        viewOf(targetGroup.panes[1]!.id),
        moved,
      ];
      nextRatios = [...targetGroup.paneRatios, 1];
    } else {
      nextPanes = [
        viewOf(targetGroup.panes[0]!.id),
        viewOf(targetGroup.panes[1]!.id),
        moved,
      ];
      nextRatios = targetGroup.paneRatios;
    }
  }
  const nextTarget: DockSlot = {
    ...target,
    openIntent: true,
    group: makeGroup(targetViews, nextPanes, nextRatios),
  };
  const nextSource = removeViewFromSource(source, viewId);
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
    const activated = setActivePaneView(target, viewId, 0);
    return setSlot(docks, edge, { ...activated, openIntent: true });
  }
  const group = target.group;
  const moved = viewOf(viewId);
  const views = [moved, ...group.views.filter((view) => view.id !== viewId)];
  const panes =
    group.panes.length === 0
      ? [moved]
      : [moved, ...group.panes.slice(1).map((pane) => viewOf(pane.id))];
  const ratios = group.panes.length === 0 ? [1] : group.paneRatios;
  return setSlot(docks, edge, {
    ...target,
    openIntent: true,
    group: makeGroup(views, panes, ratios),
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
      const group = slot.group;
      if (group.panes.length < 2) return docks;
      const ratio = clampDockSplitRatio(command.ratio);
      let raw: number[];
      if (group.panes.length === 2) {
        raw = [ratio, 1 - ratio];
      } else {
        const rest = group.paneRatios.slice(1);
        const restTotal = rest.reduce((sum, value) => sum + value, 0);
        raw = [
          ratio,
          ...rest.map((value) => (restTotal > 0 ? (value / restTotal) * (1 - ratio) : 1)),
        ];
      }
      const paneRatios = normalizePaneRatios(raw, group.panes.length);
      if (ratiosEqual(group.paneRatios, paneRatios)) return docks;
      return setSlot(docks, command.edge, withGroup(slot, makeGroup(group.views, group.panes, paneRatios)));
    }
    case "SET_PANE_RATIOS": {
      const slot = docks[command.edge];
      const group = slot.group;
      if (group.panes.length === 0) return docks;
      if (!Array.isArray(command.ratios) || command.ratios.length !== group.panes.length) {
        return docks;
      }
      const paneRatios = normalizePaneRatios(command.ratios, group.panes.length);
      if (ratiosEqual(group.paneRatios, paneRatios)) return docks;
      return setSlot(docks, command.edge, withGroup(slot, makeGroup(group.views, group.panes, paneRatios)));
    }
    case "SET_ACTIVE_VIEW": {
      const slot = docks[command.edge];
      if (!slotOwnsView(slot, command.view)) return docks;
      const paneIndex =
        command.paneIndex !== undefined ? command.paneIndex : paneIndexForKey(command.pane);
      const next = setActivePaneView(slot, command.view, paneIndex);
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
      if (group.panes.length === 0) return docks;
      if (!slotOwnsView(slot, command.view)) return docks;
      if (group.panes.some((pane) => pane.id === command.view)) return docks;
      if (group.panes.length >= MAX_DOCK_PANES) return docks;
      const nextPanes = [...group.panes, viewOf(command.view)];
      const nextRatios = normalizePaneRatios([...group.paneRatios, 1], nextPanes.length);
      return setSlot(docks, command.edge, withGroup(slot, makeGroup(group.views, nextPanes, nextRatios)));
    }
    case "MERGE_PANE": {
      const slot = docks[command.edge];
      const group = slot.group;
      if (group.panes.length <= 1) return docks;
      return setSlot(
        docks,
        command.edge,
        withGroup(slot, makeGroup(group.views, [group.panes[0]!], [1])),
      );
    }
    case "CLOSE_PANE": {
      const slot = docks[command.edge];
      const group = slot.group;
      const paneIndex = Number.isFinite(command.paneIndex)
        ? Math.floor(command.paneIndex)
        : -1;
      if (paneIndex < 0 || paneIndex >= group.panes.length) return docks;
      if (group.panes.length > 1) {
        const { panes, ratios } = removePaneAt(group, paneIndex);
        return setSlot(
          docks,
          command.edge,
          withGroup(slot, makeGroup(group.views, panes, ratios)),
        );
      }
      const current = group.panes[0]!;
      const oldIndex = group.views.findIndex((view) => view.id === current.id);
      const remaining = group.views.filter((view) => view.id !== current.id);
      if (remaining.length === 0) {
        // ~keep 关闭最后一个视图：仅收起该栏，视图归属已清空。
        return setSlot(docks, command.edge, {
          ...slot,
          open: false,
          openIntent: false,
          group: makeGroup([], [], []),
        });
      }
      const adjacent =
        remaining[Math.min(Math.max(oldIndex, 0), remaining.length - 1)] ?? remaining[0]!;
      return setSlot(
        docks,
        command.edge,
        withGroup(slot, makeGroup(remaining, [adjacent], [1])),
      );
    }
    default:
      return docks;
  }
}

function ratiosEqual(a: readonly number[], b: readonly number[]): boolean {
  if (a.length !== b.length) return false;
  for (let index = 0; index < a.length; index += 1) {
    if (Math.abs((a[index] ?? 0) - (b[index] ?? 0)) > DOCK_RATIO_EPSILON) return false;
  }
  return true;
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
      x.widthRatio !== y.widthRatio
    ) {
      return false;
    }
    const xg = x.group;
    const yg = y.group;
    if (xg.views.length !== yg.views.length) return false;
    if (xg.panes.length !== yg.panes.length) return false;
    if (!ratiosEqual(xg.paneRatios, yg.paneRatios)) return false;
    for (let index = 0; index < xg.views.length; index += 1) {
      if (xg.views[index]?.id !== yg.views[index]?.id) return false;
    }
    for (let index = 0; index < xg.panes.length; index += 1) {
      if (xg.panes[index]?.id !== yg.panes[index]?.id) return false;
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

// ~keep 单一归属不变量校验：左右栏与栏内不重复拥有同一 View；panes 必属本栏且互异，数量与比例受约束。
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
    if (group.views.length === 0 && group.panes.length > 0) {
      errors.push(`${edge}: panes present without views`);
    }
    if (group.views.length > 0 && group.panes.length === 0) {
      errors.push(`${edge}: panes missing for non-empty views`);
    }
    if (group.panes.length > MAX_DOCK_PANES) {
      errors.push(`${edge}: too many panes: ${group.panes.length}`);
    }
    if (group.paneRatios.length !== group.panes.length) {
      errors.push(
        `${edge}: paneRatios length ${group.paneRatios.length} != panes ${group.panes.length}`,
      );
    }
    const shown = new Set<DockViewId>();
    for (const pane of group.panes) {
      if (!ids.has(pane.id)) {
        errors.push(`${edge}: pane view not owned: ${pane.id}`);
      }
      if (shown.has(pane.id)) {
        errors.push(`${edge}: duplicate pane view: ${pane.id}`);
      }
      shown.add(pane.id);
    }
    if (group.panes.length <= 1) {
      if (
        group.panes.length === 1 &&
        (group.paneRatios.length !== 1 ||
          Math.abs((group.paneRatios[0] ?? 0) - 1) > DOCK_RATIO_EPSILON)
      ) {
        errors.push(`${edge}: single pane ratio must be 1`);
      }
    } else {
      for (const ratio of group.paneRatios) {
        if (
          !Number.isFinite(ratio) ||
          ratio < DOCK_SPLIT_RATIO_MIN - DOCK_RATIO_EPSILON ||
          ratio > DOCK_SPLIT_RATIO_MAX + DOCK_RATIO_EPSILON
        ) {
          errors.push(`${edge}: pane ratio out of bounds: ${ratio}`);
        }
      }
      const total = group.paneRatios.reduce((sum, ratio) => sum + ratio, 0);
      if (Math.abs(total - 1) > DOCK_RATIO_EPSILON) {
        errors.push(`${edge}: pane ratios do not sum to 1: ${total}`);
      }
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
    if (placement === "tabStrip" && payload.paneIndex === 0) return null;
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
