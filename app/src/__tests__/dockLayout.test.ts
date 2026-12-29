// ~keep
// Dock 纯状态层单测：Slot/PaneGroup/View 不变量、布局指令、跨栏/分屏合并、空间门控与落点契约。

import { expect, test } from "nsh/test";
import {
  DOCK_MAX_WIDTH_COLS,
  DOCK_MIN_MAIN_COLS,
  DOCK_MIN_WIDTH_COLS,
  DOCK_SPLIT_RATIO_MAX,
  DOCK_SPLIT_RATIO_MIN,
  MAX_DOCK_PANES,
  clampDockWidthCols,
  createInitialDocks,
  docksEqual,
  parseDockDragPayload,
  normalizeDocks,
  reduceDockLayout,
  resolveDockDropCommand,
  resolveDockDropZone,
  resolveDockWidths,
  resolveStageDropZone,
  syncDockLayout,
  validateDockLayout,
  type DockLayoutCommand,
  type DockViewId,
  type DocksState,
} from "../dockLayout";
import {
  deserializeDockLayout,
  serializeDockLayout,
} from "../store/dockPersistence";

const WIDE = { canShow: true };
const NARROW = { canShow: false };

function apply(docks: DocksState, command: DockLayoutCommand, canShow = true) {
  return reduceDockLayout(docks, command, canShow);
}

function applyAll(docks: DocksState, commands: readonly DockLayoutCommand[], canShow = true) {
  let next = docks;
  for (const command of commands) {
    next = reduceDockLayout(next, command, canShow).docks;
    expect(validateDockLayout(next)).toEqual([]);
  }
  return next;
}

function primary(docks: DocksState, edge: "left" | "right"): DockViewId | null {
  return docks[edge].group.primary?.id ?? null;
}

function split(docks: DocksState, edge: "left" | "right"): DockViewId | null {
  return docks[edge].group.split?.id ?? null;
}

function panes(docks: DocksState, edge: "left" | "right"): string[] {
  return docks[edge].group.panes.map((view) => view.id);
}

function ratios(docks: DocksState, edge: "left" | "right"): number[] {
  return [...docks[edge].group.paneRatios];
}

function ids(docks: DocksState, edge: "left" | "right"): string[] {
  return docks[edge].group.views.map((view) => view.id);
}

function opened(): DocksState {
  return applyAll(createInitialDocks(), [
    { type: "TOGGLE_SLOT", edge: "left" },
    { type: "TOGGLE_SLOT", edge: "right" },
  ]);
}

test("默认三层模型：左右栏 View 单一归属、primary 存在且不变量成立", () => {
  const docks = createInitialDocks();
  expect(validateDockLayout(docks)).toEqual([]);
  expect(docks.left.open).toBe(false);
  expect(docks.left.openIntent).toBe(false);
  expect(primary(docks, "left")).toBe("threads");
  expect(primary(docks, "right")).toBe("inspect");
  expect(split(docks, "left")).toBeNull();
  expect(ids(docks, "left")).toEqual([
    "threads",
    "mcp",
    "btw",
    "files",
    "outline",
    "tasks",
    "logs",
    "diffs",
  ]);
  expect(ids(docks, "right")).toEqual(["inspect", "surface"]);
  expect(panes(docks, "left")).toEqual(["threads"]);
  expect(ratios(docks, "left")).toEqual([1]);
  expect(docks.left.widthRatio).toBeGreaterThan(0);
});

test("打开/关闭：openIntent 是意图，close 清除意图；空栏重开按默认页补齐且不重复接管他栏 View", () => {
  let docks = apply(createInitialDocks(), { type: "OPEN_SLOT", edge: "left" }).docks;
  expect(docks.left.open).toBe(true);
  expect(docks.left.openIntent).toBe(true);

  const openedBoth = apply(docks, { type: "TOGGLE_SLOT", edge: "right" }).docks;
  // ~keep 右栏排空：inspect/surface 依次移到左栏，最后源栏关闭并清除打开意图。
  docks = applyAll(openedBoth, [
    { type: "SET_ACTIVE_VIEW", edge: "right", view: "inspect" },
    { type: "MOVE_VIEW", view: "inspect", from: "right", to: "left" },
    { type: "MOVE_VIEW", view: "surface", from: "right", to: "left" },
  ]);
  expect(docks.right.open).toBe(false);
  expect(docks.right.openIntent).toBe(false);
  expect(ids(docks, "right")).toEqual([]);
  expect(docks.right.group.primary).toBeNull();
  expect(docks.right.group.split).toBeNull();
  expect(primary(docks, "left")).toBe("surface");
  expect(ids(docks, "left")).toContain("inspect");
  expect(ids(docks, "left")).toContain("surface");
  expect(validateDockLayout(docks)).toEqual([]);

  // ~keep 默认右栏两页均被左栏拥有：重新打开右栏为空组，不重复接管。
  docks = apply(docks, { type: "TOGGLE_SLOT", edge: "right" }).docks;
  expect(docks.right.open).toBe(true);
  expect(ids(docks, "right")).toEqual([]);
  expect(docks.right.group.primary).toBeNull();
  expect(validateDockLayout(docks)).toEqual([]);

  // ~keep 显式关闭清意图但保留视图归属，重开恢复原布局。
  const closed = apply(openedBoth, { type: "CLOSE_SLOT", edge: "left" }).docks;
  expect(closed.left.open).toBe(false);
  expect(closed.left.openIntent).toBe(false);
  expect(ids(closed, "left")).toEqual(ids(openedBoth, "left"));
  const reopened = apply(closed, { type: "TOGGLE_SLOT", edge: "left" }).docks;
  expect(reopened.left.open).toBe(true);
  expect(primary(reopened, "left")).toBe(primary(openedBoth, "left"));
});

test("分屏/合并：SPLIT_PANE 追加至最多三分屏，MERGE_PANE 回单屏且比例钳制归一", () => {
  let docks = opened();
  docks = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  expect(primary(docks, "left")).toBe("threads");
  expect(split(docks, "left")).toBe("files");
  expect(panes(docks, "left")).toEqual(["threads", "files"]);
  expect(validateDockLayout(docks)).toEqual([]);

  // ~keep 同 View 不能上下重复显示；他栏 View 也不能直接分屏进来。
  const same = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "threads" });
  expect(same.changed).toBe(false);
  const foreign = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "inspect" });
  expect(foreign.changed).toBe(false);

  const three = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "logs" }).docks;
  expect(panes(three, "left")).toEqual(["threads", "files", "logs"]);
  expect(ratios(three, "left").length).toBe(3);
  expect(ratios(three, "left").reduce((sum, value) => sum + value, 0)).toBeCloseTo(1, 9);
  for (const ratio of ratios(three, "left")) {
    expect(ratio).toBeGreaterThanOrEqual(DOCK_SPLIT_RATIO_MIN);
    expect(ratio).toBeLessThanOrEqual(DOCK_SPLIT_RATIO_MAX);
  }
  expect(validateDockLayout(three)).toEqual([]);

  // ~keep 最多 3 个竖向分屏：达到上限后继续 SPLIT_PANE 无操作。
  expect(panes(three, "left")).toHaveLength(MAX_DOCK_PANES);
  expect(apply(three, { type: "SPLIT_PANE", edge: "left", view: "outline" }).changed).toBe(false);

  const merged = apply(three, { type: "MERGE_PANE", edge: "left" }).docks;
  expect(split(merged, "left")).toBeNull();
  expect(primary(merged, "left")).toBe("threads");
  expect(panes(merged, "left")).toEqual(["threads"]);
  expect(ratios(merged, "left")).toEqual([1]);
  expect(apply(merged, { type: "MERGE_PANE", edge: "left" }).changed).toBe(false);

  const low = apply(docks, { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.01 }).docks;
  expect(ratios(low, "left")[0]).toBeCloseTo(DOCK_SPLIT_RATIO_MIN, 9);
  expect(ratios(low, "left")[1]).toBeCloseTo(1 - DOCK_SPLIT_RATIO_MIN, 9);
  const high = apply(docks, { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.99 }).docks;
  expect(ratios(high, "left")[0]).toBeCloseTo(DOCK_SPLIT_RATIO_MAX, 9);
  expect(ratios(high, "left")[1]).toBeCloseTo(1 - DOCK_SPLIT_RATIO_MAX, 9);
  expect(validateDockLayout(high)).toEqual([]);
  const nan = apply(docks, { type: "SET_SPLIT_RATIO", edge: "left", ratio: Number.NaN }).docks;
  expect(ratios(nan, "left")[0]).toBeCloseTo(0.5, 9);

  // ~keep SET_PANE_RATIOS 对 3 分屏做最小比例钳制与归一化。
  const clamped = apply(three, {
    type: "SET_PANE_RATIOS",
    edge: "left",
    ratios: [0.1, 0.1, 0.8],
  }).docks;
  expect(ratios(clamped, "left")[0]).toBeCloseTo(DOCK_SPLIT_RATIO_MIN, 9);
  expect(ratios(clamped, "left")[1]).toBeCloseTo(DOCK_SPLIT_RATIO_MIN, 9);
  expect(ratios(clamped, "left")[2]).toBeCloseTo(1 - DOCK_SPLIT_RATIO_MIN * 2, 9);
  expect(ratios(clamped, "left").reduce((sum, value) => sum + value, 0)).toBeCloseTo(1, 9);
  expect(validateDockLayout(clamped)).toEqual([]);
  expect(apply(clamped, { type: "SET_PANE_RATIOS", edge: "left", ratios: [1] }).changed).toBe(false);
});

test("切换 View：本栏网格直点切换；选中另一面板视图时交换上下，避免同一 View 双占", () => {
  let docks = opened();
  docks = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  docks = applyAll(docks, [
    { type: "SET_ACTIVE_VIEW", edge: "left", view: "logs", pane: "primary" },
  ]);
  expect(primary(docks, "left")).toBe("logs");
  expect(split(docks, "left")).toBe("files");
  expect(validateDockLayout(docks)).toEqual([]);

  // ~keep 下方分屏选择当前上方视图：两者交换，原上方视图落到下方。
  docks = apply(docks, { type: "SET_ACTIVE_VIEW", edge: "left", view: "logs", pane: "split" }).docks;
  expect(primary(docks, "left")).toBe("files");
  expect(split(docks, "left")).toBe("logs");
  expect(validateDockLayout(docks)).toEqual([]);

  docks = apply(docks, { type: "SET_ACTIVE_VIEW", edge: "left", view: "outline", pane: "split" }).docks;
  expect(split(docks, "left")).toBe("outline");
  expect(validateDockLayout(docks)).toEqual([]);

  const foreign = apply(docks, { type: "SET_ACTIVE_VIEW", edge: "left", view: "inspect" });
  expect(foreign.changed).toBe(false);
  const splitPane = apply(docks, { type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp", pane: "split" }).docks;
  expect(split(splitPane, "left")).toBe("mcp");
  expect(primary(splitPane, "left")).toBe("files");
});

test("跨栏 MOVE_VIEW：插入目标首位并激活；源栏选相邻或分屏自动合并；排空关闭清意图", () => {
  let docks = opened();
  // ~keep 源栏单栏移走当前 View：源栏选相邻页。
  let firstMove = apply(docks, {
    type: "MOVE_VIEW",
    view: "threads",
    from: "left",
    to: "right",
  }).docks;
  expect(firstMove.left.open).toBe(true);
  expect(primary(firstMove, "left")).toBe("mcp");
  expect(firstMove.right.open).toBe(true);
  expect(ids(firstMove, "right")[0]).toBe("threads");
  expect(primary(firstMove, "right")).toBe("threads");
  expect(split(firstMove, "right")).toBeNull();
  expect(validateDockLayout(firstMove)).toEqual([]);

  // ~keep 源栏分屏移走上方视图：下方视图自动合并为单栏主视图。
  docks = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  let moved = apply(docks, { type: "MOVE_VIEW", view: "threads", from: "left", to: "right" }).docks;
  expect(primary(moved, "left")).toBe("files");
  expect(split(moved, "left")).toBeNull();
  expect(primary(moved, "right")).toBe("threads");
  expect(split(moved, "right")).toBeNull();
  expect(validateDockLayout(moved)).toEqual([]);

  // ~keep 移走下方视图：上方保持不变，分屏收起。
  docks = apply(opened(), { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  moved = apply(docks, { type: "MOVE_VIEW", view: "files", from: "left", to: "right" }).docks;
  expect(primary(moved, "left")).toBe("threads");
  expect(split(moved, "left")).toBeNull();
  expect(primary(moved, "right")).toBe("files");
  expect(ids(moved, "right")[0]).toBe("files");

  // ~keep 目标栏原本分屏：tabStrip 移动只替换上方并保留下方分屏。
  let targetSplit = apply(docks, { type: "SPLIT_PANE", edge: "right", view: "surface" }).docks;
  targetSplit = apply(targetSplit, { type: "MOVE_VIEW", view: "btw", from: "left", to: "right" }).docks;
  expect(primary(targetSplit, "right")).toBe("btw");
  expect(split(targetSplit, "right")).toBe("surface");
  expect(validateDockLayout(targetSplit)).toEqual([]);

  // ~keep 拖到上半区：单栏目标变成 moved 在上、原主视图在下。
  let upper = apply(docks, {
    type: "MOVE_VIEW",
    view: "files",
    from: "left",
    to: "right",
    placement: "upper",
  }).docks;
  expect(primary(upper, "right")).toBe("files");
  expect(split(upper, "right")).toBe("inspect");
  expect(ids(upper, "right")[0]).toBe("files");
  expect(validateDockLayout(upper)).toEqual([]);

  // ~keep 拖到下半区：原主视图留上，moved 成为下方分屏。
  const lower = apply(docks, {
    type: "MOVE_VIEW",
    view: "files",
    from: "left",
    to: "right",
    placement: "lower",
  }).docks;
  expect(primary(lower, "right")).toBe("inspect");
  expect(split(lower, "right")).toBe("files");
  expect(validateDockLayout(lower)).toEqual([]);
});

test("同槽拖拽落点：tabStrip 合并为单栏当前视图，upper 交换上下，lower 交换或拆出候选", () => {
  let docks = apply(opened(), { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  const payload = (view: DockViewId, paneIndex: number) => ({
    kind: "dock-view" as const,
    view,
    from: "left" as const,
    paneIndex,
  });
  // ~keep 下方视图拖回顶部胶囊区：合并回单栏并设为当前。
  let command = resolveDockDropCommand(docks, payload("files", 1), {
    zone: "tabStrip",
    edge: "left",
  });
  expect(command).toEqual({
    type: "MOVE_VIEW",
    view: "files",
    from: "left",
    to: "left",
    placement: "tabStrip",
  });
  docks = apply(docks, command!).docks;
  expect(primary(docks, "left")).toBe("files");
  expect(split(docks, "left")).toBeNull();

  // ~keep 已处于顶部的视图再落 tabStrip 无指令。
  expect(
    resolveDockDropCommand(docks, payload("files", 0), { zone: "tabStrip", edge: "left" }),
  ).toBeNull();

  // ~keep 分屏状态下把下方视图拖到上半区 = 交换上下。
  docks = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "logs" }).docks;
  command = resolveDockDropCommand(docks, payload("logs", 1), { zone: "upper", edge: "left" });
  let swapped = apply(docks, command!).docks;
  expect(primary(swapped, "left")).toBe("logs");
  expect(split(swapped, "left")).toBe("files");
  expect(validateDockLayout(swapped)).toEqual([]);

  // ~keep 单栏把当前视图拖到下半区：用本栏下一个候选填上半屏，拖动视图落在下方。
  command = resolveDockDropCommand(swapped, payload("logs", 0), { zone: "lower", edge: "left" });
  swapped = apply(swapped, command!).docks;
  expect(primary(swapped, "left")).toBe("files");
  expect(split(swapped, "left")).toBe("logs");
  expect(validateDockLayout(swapped)).toEqual([]);

  // ~keep 上方视图拖到下半区 = 交换上下。
  const bottom = apply(swapped, payloadToCommand("files", "lower")).docks;
  expect(primary(bottom, "left")).toBe("logs");
  expect(split(bottom, "left")).toBe("files");
});

function payloadToCommand(
  view: DockViewId,
  zone: "tabStrip" | "upper" | "lower",
): DockLayoutCommand {
  return {
    type: "MOVE_VIEW",
    view,
    from: "left",
    to: "left",
    placement: zone,
  };
}

test("OPEN_VIEW：命令面板/斜杠命令统一入口，未归属补入、本栏切换、他栏移动并打开", () => {
  let docks = createInitialDocks();
  // ~keep 未归属（构造空左栏仅有部分视图）：插入目标首位并打开，保留原分屏或补齐。
  let sparse: DocksState = {
    ...docks,
    left: {
      ...docks.left,
      group: {
        ...docks.left.group,
        views: [{ id: "threads" }],
        panes: [{ id: "threads" }],
        paneRatios: [1],
        primary: { id: "threads" },
        split: null,
      },
    },
  };
  sparse = apply(sparse, { type: "OPEN_VIEW", edge: "left", view: "outline" }).docks;
  expect(primary(sparse, "left")).toBe("outline");
  expect(ids(sparse, "left")[0]).toBe("outline");
  expect(sparse.left.openIntent).toBe(true);
  expect(validateDockLayout(sparse)).toEqual([]);

  // ~keep 本栏已拥有：仅切换当前视图并置打开意图，不改归属。
  docks = apply(opened(), { type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp" }).docks;
  const beforeLeft = ids(docks, "left");
  docks = apply(docks, { type: "OPEN_VIEW", edge: "left", view: "mcp" }).docks;
  expect(primary(docks, "left")).toBe("mcp");
  expect(ids(docks, "left")).toEqual(beforeLeft);

  // ~keep 他栏拥有：移动插入目标首位并激活，打开目标栏；源栏非空保留并选相邻。
  docks = apply(docks, { type: "OPEN_VIEW", edge: "right", view: "mcp" }).docks;
  expect(primary(docks, "right")).toBe("mcp");
  expect(ids(docks, "right")[0]).toBe("mcp");
  expect(docks.right.open).toBe(true);
  expect(docks.left.open).toBe(true);
  expect(primary(docks, "left")).toBe("btw");
  expect(ids(docks, "left")).not.toContain("mcp");
  expect(validateDockLayout(docks)).toEqual([]);
});

test("宽度单真源：widthRatio 经纯函数解析并按主栏最小列数钳制，左右同时打开时回退较大者", () => {
  const both = opened();
  expect(resolveDockWidths(both, 120)).toEqual({ left: 28, right: 28 });
  expect(resolveDockWidths(both, 100)).toEqual({ left: 28, right: 28 });
  expect(resolveDockWidths(both, 86)).toEqual({ left: 23, right: 23 });
  const onlyLeft = apply(both, { type: "CLOSE_SLOT", edge: "right" }).docks;
  expect(resolveDockWidths(onlyLeft, 86)).toEqual({ left: 28, right: 28 });
  const minViewport = 80;
  const resolved = resolveDockWidths(both, minViewport);
  expect(resolved.left + resolved.right).toBeLessThanOrEqual(
    Math.max(0, minViewport - DOCK_MIN_MAIN_COLS) + 0,
  );
  expect(resolved.left).toBeGreaterThanOrEqual(DOCK_MIN_WIDTH_COLS);
  expect(resolved.right).toBeGreaterThanOrEqual(DOCK_MIN_WIDTH_COLS);

  const wider = apply(onlyLeft, { type: "SET_WIDTH_RATIO", edge: "left", ratio: 0.8 }).docks;
  expect(resolveDockWidths(wider, 120).left).toBe(48);
  const clamped = apply(wider, { type: "SET_WIDTH_RATIO", edge: "left", ratio: 99 }).docks;
  expect(clamped.left.widthRatio).toBe(1);
  expect(resolveDockWidths(clamped, 120).left).toBe(DOCK_MAX_WIDTH_COLS);
  expect(validateDockLayout(clamped)).toEqual([]);
  const zero = apply(wider, { type: "SET_WIDTH_RATIO", edge: "left", ratio: 0 }).docks;
  expect(resolveDockWidths(zero, 120).left).toBe(DOCK_MIN_WIDTH_COLS);
});

test("空间门控：canShowDocks=false 仅隐藏并保留意图，恢复可见后恢复；关闭清意图", () => {
  let docks = opened();
  docks = apply(docks, { type: "SPLIT_PANE", edge: "left", view: "files" }).docks;
  const hidden = syncDockLayout(docks, false);
  expect(hidden.left.open).toBe(false);
  expect(hidden.right.open).toBe(false);
  expect(hidden.left.openIntent).toBe(true);
  expect(ids(hidden, "left")).toEqual(ids(docks, "left"));
  expect(split(hidden, "left")).toBe("files");
  const restored = syncDockLayout(hidden, true);
  expect(restored.left.open).toBe(true);
  expect(restored.right.open).toBe(true);
  expect(split(restored, "left")).toBe("files");
  expect(docksEqual(restored, docks)).toBe(true);

  const openedNarrow = apply(createInitialDocks(), { type: "OPEN_SLOT", edge: "left" }, false).docks;
  expect(openedNarrow.left.open).toBe(false);
  expect(openedNarrow.left.openIntent).toBe(true);
  expect(syncDockLayout(openedNarrow, true).left.open).toBe(true);

  const closed = apply(openedNarrow, { type: "CLOSE_SLOT", edge: "left" }, false).docks;
  expect(closed.left.open).toBe(false);
  expect(closed.left.openIntent).toBe(false);
  expect(syncDockLayout(closed, true).left.open).toBe(false);

  // ~keep 跨栏移动在空间不足时也保留目标栏意图，恢复可见后显示。
  const narrowMove = apply(
    apply(createInitialDocks(), { type: "OPEN_SLOT", edge: "left" }).docks,
    { type: "MOVE_VIEW", view: "threads", from: "left", to: "right" },
    false,
  ).docks;
  expect(narrowMove.right.open).toBe(false);
  expect(narrowMove.right.openIntent).toBe(true);
  expect(syncDockLayout(narrowMove, true).right.open).toBe(true);
  expect(primary(syncDockLayout(narrowMove, true), "right")).toBe("threads");
});

test("落点契约：tabStrip/upper/lower 与舞台两侧边缘解析为统一 MOVE_VIEW 指令", () => {
  expect(resolveDockDropZone(10, 800, 24)).toBe("tabStrip");
  expect(resolveDockDropZone(24, 800, 24)).toBe("tabStrip");
  expect(resolveDockDropZone(100, 800, 24)).toBe("upper");
  expect(resolveDockDropZone(400, 800, 24)).toBe("upper");
  expect(resolveDockDropZone(700, 800, 24)).toBe("lower");
  expect(resolveDockDropZone(-1, 800, 24)).toBeNull();
  expect(resolveDockDropZone(10, 0, 24)).toBeNull();
  expect(resolveDockDropZone(10, 800, 800)).toBe("tabStrip");

  expect(resolveStageDropZone(10, 1000)).toBe("stageLeft");
  expect(resolveStageDropZone(190, 1000)).toBe("stageLeft");
  expect(resolveStageDropZone(500, 1000)).toBeNull();
  expect(resolveStageDropZone(850, 1000)).toBe("stageRight");
  expect(resolveStageDropZone(1001, 1000)).toBeNull();

  const docks = opened();
  const payload = { kind: "dock-view", view: "threads", from: "left", paneIndex: 0 } as const;
  expect(parseDockDragPayload(payload)).toEqual(payload);
  expect(parseDockDragPayload({ ...payload, view: "nope" })).toBeNull();
  expect(parseDockDragPayload("bad")).toBeNull();

  // ~keep 落入右栏顶部胶囊区：合并进右栏视图列表并设为当前视图。
  const tab = resolveDockDropCommand(docks, payload, { zone: "tabStrip", edge: "right" });
  expect(tab).toEqual({
    type: "MOVE_VIEW",
    view: "threads",
    from: "left",
    to: "right",
    placement: "tabStrip",
  });
  let next = apply(docks, tab!).docks;
  expect(primary(next, "right")).toBe("threads");
  expect(validateDockLayout(next)).toEqual([]);

  // ~keep 落入右栏上半区：右栏拆成上下分屏，上半=moved、下半=原主视图。
  const upper = resolveDockDropCommand(opened(), payload, { zone: "upper", edge: "right" });
  next = apply(opened(), upper!).docks;
  expect(primary(next, "right")).toBe("threads");
  expect(split(next, "right")).toBe("inspect");
  expect(validateDockLayout(next)).toEqual([]);

  // ~keep 落入右栏下半区：原主视图留上、moved 在下方。
  const lower = resolveDockDropCommand(opened(), payload, { zone: "lower", edge: "right" });
  next = apply(opened(), lower!).docks;
  expect(primary(next, "right")).toBe("inspect");
  expect(split(next, "right")).toBe("threads");
  expect(validateDockLayout(next)).toEqual([]);

  // ~keep 落入主舞台右缘：自动打开右槽并停靠 moved；左缘在同侧为无指令。
  const stageRight = resolveDockDropCommand(opened(), payload, { zone: "stageRight" });
  expect(stageRight).toEqual({
    type: "MOVE_VIEW",
    view: "threads",
    from: "left",
    to: "right",
    placement: "tabStrip",
  });
  next = apply(createInitialDocks(), {
    type: "TOGGLE_SLOT",
    edge: "left",
  }).docks;
  const fromLeft = resolveDockDropCommand(next, payload, { zone: "stageRight" });
  next = apply(next, fromLeft!).docks;
  expect(next.right.open).toBe(true);
  expect(primary(next, "right")).toBe("threads");
  expect(validateDockLayout(next)).toEqual([]);
  expect(resolveDockDropCommand(next, payload, { zone: "stageLeft" })).toBeNull();

  // ~keep 舞台落点从右栏到左缘：自动打开左槽并停靠。
  const rightPayload = { kind: "dock-view", view: "inspect", from: "right", paneIndex: 0 } as const;
  const stageLeft = resolveDockDropCommand(createInitialDocks(), rightPayload, { zone: "stageLeft" });
  next = apply(createInitialDocks(), stageLeft!).docks;
  expect(next.left.open).toBe(true);
  expect(primary(next, "left")).toBe("inspect");
  expect(validateDockLayout(next)).toEqual([]);
});

test("穷举指令序列后单一归属与 primary/split 不变量始终成立", () => {
  let docks = createInitialDocks();
  const commands: DockLayoutCommand[] = [
    { type: "TOGGLE_SLOT", edge: "left" },
    { type: "TOGGLE_SLOT", edge: "right" },
    { type: "SPLIT_PANE", edge: "left", view: "files" },
    { type: "SPLIT_PANE", edge: "right", view: "surface" },
    { type: "MOVE_VIEW", view: "threads", from: "left", to: "right", placement: "upper" },
    { type: "MOVE_VIEW", view: "inspect", from: "right", to: "left", placement: "lower" },
    { type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp" },
    { type: "SET_ACTIVE_VIEW", edge: "left", view: "inspect", pane: "split" },
    { type: "OPEN_VIEW", edge: "left", view: "outline" },
    { type: "SPLIT_PANE", edge: "left", view: "outline" },
    { type: "MOVE_VIEW", view: "outline", from: "left", to: "left", placement: "tabStrip" },
    { type: "MERGE_PANE", edge: "right" },
    { type: "MOVE_VIEW", view: "surface", from: "right", to: "left", placement: "lower" },
    { type: "SET_WIDTH_RATIO", edge: "right", ratio: 0.6 },
    { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.3 },
    { type: "CLOSE_SLOT", edge: "left" },
    { type: "TOGGLE_SLOT", edge: "left" },
    { type: "OPEN_SLOT", edge: "right" },
  ];
  for (const command of commands) {
    const result = apply(docks, command);
    expect(validateDockLayout(result.docks)).toEqual([]);
    // ~keep 幂等性：第二条相同指令不应改变状态到破坏不变量的新结构；无操作时保持引用。
    if (!result.changed) expect(result.docks).toBe(docks);
    docks = result.docks;
  }
  expect(validateDockLayout(docks)).toEqual([]);
  const allIds = [...ids(docks, "left"), ...ids(docks, "right")];
  expect(new Set(allIds).size).toBe(allIds.length);
});
test("损坏 Dock 快照单归属修复、有限宽度钳制与持久化安全回落", () => {
  const corrupted = {
    left: {
      openIntent: true,
      widthRatio: Number.NaN,
      group: {
        views: ["threads", "threads", "mcp", "inspect", "not-a-view"],
        primary: { id: "inspect" },
        split: { id: "threads" },
        splitRatio: 99,
      },
    },
    right: {
      openIntent: true,
      widthRatio: 0.5,
      group: {
        views: ["inspect", "surface", "mcp"],
        primary: { id: "mcp" },
        split: { id: "inspect" },
        splitRatio: Number.NaN,
      },
    },
  } as unknown as Partial<DocksState>;
  const normalized = normalizeDocks(corrupted);
  expect(validateDockLayout(normalized)).toEqual([]);
  expect(normalized.left.group.views.map((view) => view.id)).toEqual([
    "threads",
    "mcp",
    "inspect",
  ]);
  expect(normalized.left.group.panes.map((view) => view.id)).toEqual([
    "inspect",
    "threads",
  ]);
  expect(normalized.left.group.paneRatios[0]).toBeCloseTo(0.8, 9);
  expect(normalized.left.group.paneRatios[1]).toBeCloseTo(0.2, 9);
  expect(Number.isFinite(normalized.left.widthRatio)).toBe(true);
  expect(normalized.right.group.views.map((view) => view.id)).toEqual(["surface"]);
  expect(normalized.right.group.panes.map((view) => view.id)).toEqual(["surface"]);
  expect(normalized.right.group.paneRatios).toEqual([1]);

  for (const value of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
    const clamped = clampDockWidthCols(value, 120);
    expect(Number.isFinite(clamped)).toBe(true);
    expect(clamped).toBeGreaterThanOrEqual(DOCK_MIN_WIDTH_COLS);
  }

  let docks = createInitialDocks();
  docks = applyAll(docks, [
    { type: "OPEN_SLOT", edge: "left" },
    { type: "OPEN_SLOT", edge: "right" },
    { type: "SPLIT_PANE", edge: "left", view: "files" },
    { type: "SET_WIDTH_RATIO", edge: "left", ratio: 0.4 },
    { type: "SET_SPLIT_RATIO", edge: "left", ratio: 0.35 },
  ]);
  const restored = deserializeDockLayout(serializeDockLayout(docks));
  expect(restored).not.toBeNull();
  expect(validateDockLayout(restored!)).toEqual([]);
  expect(restored!.left.openIntent).toBe(true);
  expect(restored!.left.widthRatio).toBe(docks.left.widthRatio);
  expect(restored!.left.group.panes.map((view) => view.id)).toEqual(
    docks.left.group.panes.map((view) => view.id),
  );
  expect(restored!.left.group.paneRatios).toEqual(docks.left.group.paneRatios);
  expect(restored!.right.group.panes.map((view) => view.id)).toEqual(
    docks.right.group.panes.map((view) => view.id),
  );
  expect(deserializeDockLayout("not-json")).toBeNull();
  expect(deserializeDockLayout('{"version":2}')).toBeNull();
});

test("旧 2 分屏持久化 { primary, split, splitRatio } 无损迁移为 panes 与归一化 paneRatios", () => {
  const legacy = JSON.stringify({
    version: 1,
    left: {
      openIntent: true,
      widthRatio: 0.4,
      group: {
        views: ["threads", "mcp", "files"],
        primary: "threads",
        split: "files",
        splitRatio: 0.35,
      },
    },
    right: {
      openIntent: true,
      widthRatio: 0.5,
      group: {
        views: ["inspect", "surface"],
        primary: "inspect",
        split: null,
        splitRatio: 0.5,
      },
    },
  });
  const migrated = deserializeDockLayout(legacy);
  expect(migrated).not.toBeNull();
  expect(validateDockLayout(migrated!)).toEqual([]);
  expect(migrated!.left.group.panes.map((view) => view.id)).toEqual([
    "threads",
    "files",
  ]);
  expect(migrated!.left.group.paneRatios[0]).toBeCloseTo(0.35, 9);
  expect(migrated!.left.group.paneRatios[1]).toBeCloseTo(0.65, 9);
  expect(migrated!.left.group.paneRatios.reduce((sum, value) => sum + value, 0)).toBeCloseTo(1, 9);
  expect(migrated!.right.group.panes.map((view) => view.id)).toEqual(["inspect"]);
  expect(migrated!.right.group.paneRatios).toEqual([1]);
});

test("CLOSE_PANE：三分屏关闭任意 paneIndex 比例归一化；单分屏关闭视图切相邻或清栏", () => {
  let docks = opened();
  docks = applyAll(docks, [
    { type: "SPLIT_PANE", edge: "left", view: "files" },
    { type: "SPLIT_PANE", edge: "left", view: "logs" },
    { type: "SET_PANE_RATIOS", edge: "left", ratios: [0.2, 0.3, 0.5] },
  ]);
  expect(panes(docks, "left")).toEqual(["threads", "files", "logs"]);

  const closeFirst = apply(docks, { type: "CLOSE_PANE", edge: "left", paneIndex: 0 }).docks;
  expect(panes(closeFirst, "left")).toEqual(["files", "logs"]);
  expect(ratios(closeFirst, "left")[0]).toBeCloseTo(0.3 / 0.8, 9);
  expect(ratios(closeFirst, "left")[1]).toBeCloseTo(0.5 / 0.8, 9);
  expect(ratios(closeFirst, "left").reduce((sum, value) => sum + value, 0)).toBeCloseTo(1, 9);
  expect(validateDockLayout(closeFirst)).toEqual([]);

  const closeMiddle = apply(docks, { type: "CLOSE_PANE", edge: "left", paneIndex: 1 }).docks;
  expect(panes(closeMiddle, "left")).toEqual(["threads", "logs"]);
  expect(ratios(closeMiddle, "left")[0]).toBeCloseTo(0.2 / 0.7, 9);
  expect(ratios(closeMiddle, "left")[1]).toBeCloseTo(0.5 / 0.7, 9);
  expect(validateDockLayout(closeMiddle)).toEqual([]);

  const closeLast = apply(docks, { type: "CLOSE_PANE", edge: "left", paneIndex: 2 }).docks;
  expect(panes(closeLast, "left")).toEqual(["threads", "files"]);
  expect(ratios(closeLast, "left")[0]).toBeCloseTo(0.2 / 0.5, 9);
  expect(ratios(closeLast, "left")[1]).toBeCloseTo(0.3 / 0.5, 9);
  expect(validateDockLayout(closeLast)).toEqual([]);
  expect(apply(docks, { type: "CLOSE_PANE", edge: "left", paneIndex: 3 }).changed).toBe(false);

  // ~keep 仅剩 1 个分屏时关闭当前视图：切到栏内相邻视图，栏仍保持打开。
  let single = apply(opened(), { type: "SET_ACTIVE_VIEW", edge: "left", view: "mcp" }).docks;
  single = apply(single, { type: "CLOSE_PANE", edge: "left", paneIndex: 0 }).docks;
  expect(single.left.open).toBe(true);
  expect(single.left.openIntent).toBe(true);
  expect(ids(single, "left")).not.toContain("mcp");
  expect(panes(single, "left")).toEqual(["btw"]);
  expect(validateDockLayout(single)).toEqual([]);

  // ~keep 栏内无剩余视图时收起该栏；整栏收起开关 CLOSE_SLOT 保留视图归属，语义分离。
  let last = opened();
  last = apply(last, { type: "CLOSE_SLOT", edge: "right" }).docks;
  for (const view of ["inspect", "surface"]) {
    last = apply(last, { type: "CLOSE_PANE", edge: "right", paneIndex: 0 }).docks;
  }
  expect(ids(last, "right")).toEqual([]);
  expect(last.right.open).toBe(false);
  expect(last.right.openIntent).toBe(false);
  expect(validateDockLayout(last)).toEqual([]);
  const slotCollapsed = apply(opened(), { type: "CLOSE_SLOT", edge: "right" }).docks;
  expect(slotCollapsed.right.openIntent).toBe(false);
  expect(ids(slotCollapsed, "right")).toEqual(["inspect", "surface"]);
});
