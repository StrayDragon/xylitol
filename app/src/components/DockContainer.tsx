// ~keep
// 左右 Dock 容器：单行快切头部（胶囊 + 分屏/跨栏/关闭）+ 栏内上下分屏（可拖拽分隔条、下栏标题）。
// 全部布局状态归 dockLayout 纯 reducer，容器只消费 Store 信号并映射为统一布局指令；GUI 拖拽落点与服务端命令同源。

import {
  computed,
  effect,
  platform,
  Scroll,
  signal,
  Text,
  View,
  type JSX,
  type Signal,
  type ViewRef,
} from "nsh";
import {
  canShowDocks,
  DOCK_PANE_KEYS,
  DOCK_MAX_WIDTH_COLS,
  DOCK_MIN_WIDTH_COLS,
  DOCK_SPLIT_RATIO_MAX,
  DOCK_SPLIT_RATIO_MIN,
  MAX_DOCK_PANES,
  clampDockWidthCols,
  type DockDragPayload,
  type DockDropZone,
  type DockEdge,
  type DockViewId,
} from "../navigation";
import {
  nextSplitCandidate,
  parseDockDragPayload,
  resolveDockDropCommand,
  resolveDockDropZone,
  resolveStageDropZone,
} from "../dockLayout";
import { THREAD_STATUS_LABEL, type AppStore } from "../store";
import {
  Button,
  FacetSurface,
  GridViewMenu,
  Icon,
  Input,
  LAYOUT,
  ResizeHandle,
  TreeView,
  safeHandler,
  type UiGridViewMenuItem,
} from "../ui";
import {
  DOCK_VIEW_GRID_COLUMNS,
  DOCK_VIEW_GRID_PAGE_SIZE,
  dockViewPageOf,
  dockWidgetTitle,
  paginateDockViews,
} from "./dockWidgets";
import { classifyMcpState, MCP_PANEL_LABEL } from "./mcpState";
import { buildTraceTree } from "../selectors";
import { flattenTraceNodes, traceDiffModel } from "./inspect/trace";

export const DOCK_IDS = {
  root: (edge: string) => `dock-${edge}`,
  header: (edge: string) => `dock-header-${edge}`,
  capsule: (edge: string, pane: string) => `dock-capsule-${edge}-${pane}`,
  viewMenu: (edge: string, pane: string) => `dock-view-menu-${edge}-${pane}`,
  gridView: (edge: string, pane: string, viewId: string) =>
    `dock-grid-view-${edge}-${pane}-${viewId}`,
  gridSplit: (edge: string, pane: string, viewId: string) =>
    `dock-grid-split-${edge}-${pane}-${viewId}`,
  gridPrev: (edge: string, pane: string) => `dock-grid-prev-${edge}-${pane}`,
  gridNext: (edge: string, pane: string) => `dock-grid-next-${edge}-${pane}`,
  gridPage: (edge: string, pane: string) => `dock-grid-page-${edge}-${pane}`,
  split: (edge: string) => `dock-split-${edge}`,
  collapse: (edge: string) => `dock-collapse-${edge}`,
  move: (edge: string) => `dock-move-${edge}`,
  paneClose: (edge: string, pane: string) => `dock-pane-close-${edge}-${pane}`,
  resize: (edge: string) => `dock-resize-${edge}`,
  paneGroup: (edge: string) => `dock-pane-group-${edge}`,
  pane: (edge: string, pane: string) => `dock-pane-${edge}-${pane}`,
  splitHeader: (edge: string) => `dock-split-header-${edge}`,
  paneHeader: (edge: string, pane: string) => `dock-pane-header-${edge}-${pane}`,
  resizeSplit: (edge: string, boundary: number = 0) =>
    boundary === 0 ? `dock-resize-split-${edge}` : `dock-resize-split-${edge}-${boundary}`,
  dropHint: (edge: string) => `dock-drop-hint-${edge}`,
  empty: (edge: string) => `dock-empty-${edge}`,
  filter: (edge: string, pane: string) => `dock-filter-${edge}-${pane}`,
  threads: (edge: string) => `dock-threads-${edge}`,
  threadsTree: (edge: string) => `dock-threads-tree-${edge}`,
  mcp: (edge: string) => `dock-mcp-${edge}`,
  mcpTree: (edge: string) => `dock-mcp-tree-${edge}`,
  inspect: (edge: string) => `dock-inspect-${edge}`,
  inspectOpen: "dock-inspect-open",
  surface: (edge: string) => `dock-surface-${edge}`,
  btw: (edge: string) => `dock-btw-${edge}`,
  files: (edge: string) => `dock-files-${edge}`,
  outline: (edge: string) => `dock-outline-${edge}`,
  tasks: (edge: string) => `dock-tasks-${edge}`,
  logs: (edge: string) => `dock-logs-${edge}`,
  diffs: (edge: string) => `dock-diffs-${edge}`,
} as const;

function paneKeyForIndex(index: number): string {
  return DOCK_PANE_KEYS[index] ?? `pane-${index}`;
}

export const DOCK_STAGE_IDS = {
  root: "dock-stage-drop-zone",
  hint: (zone: string) => `dock-stage-hint-${zone}`,
} as const;

const isTerminalIdiom = platform.idiom === "terminal";

// ~keep GUI 头部行含上下内边距的总落点高度；TUI 无鼠标拖拽，不需要落点提示。
function dockHeaderBandPt(): number {
  return isTerminalIdiom ? LAYOUT.cellHeightPt : LAYOUT.desktopChromeBarPt;
}

function splitHandleHeightPt(): number {
  return isTerminalIdiom ? LAYOUT.cellHeightPt : LAYOUT.resizeHandleHitPt;
}

export function DockContainer(props: { store: AppStore; edge: DockEdge }) {
  const slot = () => props.store.docks()[props.edge];
  const group = () => slot().group;
  // ~keep S3_Inspect 独占全宽双栏工作台，自动让位隐藏左右 Dock（保留 openIntent 退出时恢复）。
  const visible = () =>
    props.store.nav().screen !== "S3_Inspect" &&
    slot().open &&
    canShowDocks(props.store.nav().context);
  const panes = () => group().panes;
  const paneRatios = () => group().paneRatios;
  const primaryView = (): DockViewId | null => panes()[0]?.id ?? null;
  const paneCount = (): number => panes().length;

  const groupHeightPt = signal(0);
  const dropZone = signal<DockDropZone | null>(null);
  const dropHeightPt = signal(0);
  const viewMenuPage = signal(0);

  const widthBounds = () => {
    const viewportCols = props.store.nav().context.viewportCols;
    const minPt = clampDockWidthCols(DOCK_MIN_WIDTH_COLS, viewportCols) * LAYOUT.cellWidthPt;
    const maxPt = Math.max(
      minPt,
      clampDockWidthCols(DOCK_MAX_WIDTH_COLS, viewportCols) * LAYOUT.cellWidthPt,
    );
    return { minPt, maxPt };
  };
  const widthPt = () => {
    const { minPt, maxPt } = widthBounds();
    const cols = props.store.dockWidths()[props.edge];
    return Math.min(maxPt, Math.max(minPt, cols * LAYOUT.cellWidthPt));
  };
  const applyWidthPt = (nextPt: number) => {
    props.store.setDockWidth(props.edge, Math.round(nextPt / LAYOUT.cellWidthPt));
  };

  const splitDisabled = (): boolean =>
    paneCount() >= MAX_DOCK_PANES || nextSplitCandidate(group()) === null;
  const moveLabel = () => (props.edge === "left" ? "移至右栏" : "移至左栏");
  const moveIcon = () => (props.edge === "left" ? "moveRight" : "moveLeft");
  const collapseLabel = () => (props.edge === "left" ? "收起左栏" : "收起右栏");
  const paneTitle = (index: number): string => {
    const id = panes()[index]?.id;
    return id ? dockWidgetTitle(id) : "无视图";
  };
  const closePaneLabel = (index: number): string => `关闭分屏：${paneTitle(index)}`;

  const splitAreaPt = () =>
    Math.max(
      1,
      groupHeightPt() - Math.max(0, paneCount() - 1) * splitHandleHeightPt(),
    );
  const paneRatio = (index: number): number => paneRatios()[index] ?? 1;
  const boundaryValuePt = (boundary: number): number => {
    const ratios = paneRatios();
    const prefix = ratios.slice(0, boundary).reduce((sum, value) => sum + value, 0);
    return (prefix + (ratios[boundary] ?? 0)) * splitAreaPt();
  };
  const boundaryMinPt = (boundary: number): number => {
    const ratios = paneRatios();
    const prefix = ratios.slice(0, boundary).reduce((sum, value) => sum + value, 0);
    return (prefix + DOCK_SPLIT_RATIO_MIN) * splitAreaPt();
  };
  const boundaryMaxPt = (boundary: number): number => {
    const ratios = paneRatios();
    const prefix = ratios.slice(0, boundary).reduce((sum, value) => sum + value, 0);
    const pairSum = (ratios[boundary] ?? 0) + (ratios[boundary + 1] ?? 0);
    const upper = Math.min(DOCK_SPLIT_RATIO_MAX, pairSum - DOCK_SPLIT_RATIO_MIN);
    return (prefix + Math.max(DOCK_SPLIT_RATIO_MIN, upper)) * splitAreaPt();
  };
  const applyBoundaryPt = (boundary: number, valuePt: number) => {
    const ratios = [...paneRatios()];
    const prefix = ratios.slice(0, boundary).reduce((sum, value) => sum + value, 0);
    const pairSum = (ratios[boundary] ?? 0) + (ratios[boundary + 1] ?? 0);
    const proposed = valuePt / splitAreaPt() - prefix;
    const upper = Math.min(DOCK_SPLIT_RATIO_MAX, pairSum - DOCK_SPLIT_RATIO_MIN);
    const nextBoundary = Math.min(
      Math.max(DOCK_SPLIT_RATIO_MIN, proposed),
      Math.max(DOCK_SPLIT_RATIO_MIN, upper),
    );
    ratios[boundary] = nextBoundary;
    ratios[boundary + 1] = pairSum - nextBoundary;
    props.store.dispatchDockCommand({
      type: "SET_PANE_RATIOS",
      edge: props.edge,
      ratios,
    });
  };

  // ~keep 菜单打开时若对应槽隐藏或该分屏消失，立即关闭浮层，避免恢复可见后意外重开。
  effect(() => {
    const menu = props.store.dockViewMenu();
    if (!menu || menu.edge !== props.edge) return;
    if (!visible()) {
      props.store.closeDockViewMenu();
      return;
    }
    if (menu.paneIndex >= panes().length) {
      props.store.closeDockViewMenu();
    }
  });

  const handleDragOver = safeHandler(
    (event: { value: unknown; x: number; y: number; width: number; height: number }) => {
      const payload = parseDockDragPayload(event.value);
      if (!payload) {
        dropZone.set(null);
        return;
      }
      const zone = resolveDockDropZone(event.y, event.height, dockHeaderBandPt());
      const command = zone
        ? resolveDockDropCommand(props.store.docks(), payload, { zone, edge: props.edge })
        : null;
      dropZone.set(command ? zone : null);
      dropHeightPt.set(event.height);
    },
  );
  const handleDragLeave = safeHandler(() => {
    dropZone.set(null);
  });
  const handleDrop = safeHandler(
    (event: { value: unknown; x: number; y: number; width: number; height: number }) => {
      const payload = parseDockDragPayload(event.value);
      dropZone.set(null);
      if (!payload) return;
      const zone = resolveDockDropZone(event.y, event.height, dockHeaderBandPt());
      if (!zone) return;
      const command = resolveDockDropCommand(props.store.docks(), payload, {
        zone,
        edge: props.edge,
      });
      if (command) props.store.dispatchDockCommand(command);
    },
  );
  const dropTopPt = (): number => {
    const zone = dropZone();
    const height = dropHeightPt();
    const header = dockHeaderBandPt();
    const content = Math.max(0, height - header);
    if (zone === "tabStrip") return 0;
    if (zone === "upper") return header;
    if (zone === "lower") return header + content / 2;
    return 0;
  };
  const dropHeight = (): number => {
    const zone = dropZone();
    if (!zone) return 0;
    const height = dropHeightPt();
    const header = dockHeaderBandPt();
    if (zone === "tabStrip") return header;
    return Math.max(0, (height - header) / 2);
  };

  return (
    <If when={visible()}>
      {() => (
        <View
          testID={DOCK_IDS.root(props.edge)}
          class="relative flex-row border-border"
          style={{ width: widthPt() }}
          canDrop={(value) => parseDockDragPayload(value) !== null}
          onDragOver={handleDragOver}
          onDragLeave={handleDragLeave}
          onDrop={handleDrop}
        >
          <If when={props.edge === "right"}>
            {() => (
              <ResizeHandle
                testID={DOCK_IDS.resize(props.edge)}
                accessibilityLabel="调整右栏宽度"
                valuePt={widthPt()}
                minPt={widthBounds().minPt}
                maxPt={widthBounds().maxPt}
                direction={-1}
                onChange={applyWidthPt}
              />
            )}
          </If>
          {/* ~keep 外框保持无填色以保留 TUI 边栏分割线，内层单独填充 sidebar Surface。 */}
          <View
            class={`flex-1 min-w-0 min-h-0 flex-col overflow-hidden bg-sidebar ${
              isTerminalIdiom ? "gap-4 px-1" : "gap-1 px-2 py-1"
            }`}
          >
            <View
              testID={DOCK_IDS.header(props.edge)}
              class={`flex-row shrink-0 items-center ${
                isTerminalIdiom ? "gap-0" : "gap-1"
              } ${
                isTerminalIdiom ? "" : "border-b border-border pb-1"
              }`}
              style={{ height: dockHeaderBandPt() }}
            >
              <DockViewCapsule
                store={props.store}
                edge={props.edge}
                paneIndex={0}
                pageSignal={viewMenuPage}
              />
              <View
                class={`flex-row shrink-0 items-center ${
                  isTerminalIdiom ? "gap-0" : "gap-0.5"
                }`}
              >
                <Button
                  testID={DOCK_IDS.split(props.edge)}
                  variant="ghost"
                  size="xs"
                  class={isTerminalIdiom ? "px-0" : "px-1"}
                  disabled={splitDisabled()}
                  accessibilityLabel="在下方分屏"
                  onPress={() => props.store.splitDockPane(props.edge)}
                >
                  <Icon name="splitPane" tone="neutral" size="xs" />
                </Button>
                <Button
                  testID={DOCK_IDS.move(props.edge)}
                  variant="ghost"
                  size="xs"
                  class={isTerminalIdiom ? "px-0" : "px-1"}
                  disabled={primaryView() === null}
                  accessibilityLabel={moveLabel()}
                  onPress={() => props.store.moveDockView(props.edge)}
                >
                  <Icon name={moveIcon()} tone="neutral" size="xs" />
                </Button>
                <Button
                  testID={DOCK_IDS.paneClose(props.edge, paneKeyForIndex(0))}
                  variant="ghost"
                  size="xs"
                  class={isTerminalIdiom ? "px-0" : "px-1"}
                  disabled={primaryView() === null}
                  accessibilityLabel={closePaneLabel(0)}
                  onPress={() =>
                    props.store.dispatchDockCommand({
                      type: "CLOSE_PANE",
                      edge: props.edge,
                      paneIndex: 0,
                    })
                  }
                >
                  <Icon name="close" tone="neutral" size="xs" />
                </Button>
                <Button
                  testID={DOCK_IDS.collapse(props.edge)}
                  variant="ghost"
                  size="xs"
                  class={isTerminalIdiom ? "px-0" : "px-1"}
                  accessibilityLabel={collapseLabel()}
                  onPress={() => props.store.toggleDock(props.edge)}
                >
                  <Icon
                    name={props.edge === "left" ? "dockLeftOpen" : "dockRightOpen"}
                    tone="primary"
                    size="xs"
                  />
                </Button>
              </View>
            </View>

            <View
              testID={DOCK_IDS.paneGroup(props.edge)}
              class="flex-1 min-w-0 min-h-0 flex-col"
              onLayout={(event: { bounds: { size: { height: number } } }) => {
                groupHeightPt.set(event.bounds.size.height);
              }}
            >
              <View
                testID={DOCK_IDS.pane(props.edge, paneKeyForIndex(0))}
                class="min-w-0 min-h-0 flex-col overflow-hidden"
                style={{
                  flexGrow: paneCount() > 0 ? paneRatio(0) : 1,
                  flexShrink: 1,
                  flexBasis: 0,
                }}
              >
                <DockPaneBody store={props.store} edge={props.edge} paneIndex={0} />
              </View>
              <If when={paneCount() > 1}>
                {() => (
                  <ResizeHandle
                    testID={DOCK_IDS.resizeSplit(props.edge, 0)}
                    accessibilityLabel="调整上下分屏比例"
                    orientation="horizontal"
                    valuePt={boundaryValuePt(0)}
                    minPt={boundaryMinPt(0)}
                    maxPt={boundaryMaxPt(0)}
                    stepPt={LAYOUT.cellHeightPt}
                    onChange={(valuePt) => {
                      applyBoundaryPt(0, valuePt);
                    }}
                  />
                )}
              </If>
              <If when={paneCount() > 1}>
                {() => (
                  <View
                    testID={DOCK_IDS.pane(props.edge, paneKeyForIndex(1))}
                    class="min-w-0 min-h-0 flex-col overflow-hidden"
                    style={{
                      flexGrow: paneRatio(1),
                      flexShrink: 1,
                      flexBasis: 0,
                    }}
                  >
                    <View
                      testID={DOCK_IDS.splitHeader(props.edge)}
                      class="flex-row shrink-0 items-center gap-1"
                      style={{ height: LAYOUT.topTabsHeightPt }}
                    >
                      <DockViewCapsule
                        store={props.store}
                        edge={props.edge}
                        paneIndex={1}
                        pageSignal={viewMenuPage}
                      />
                      <Button
                        testID={DOCK_IDS.paneClose(props.edge, paneKeyForIndex(1))}
                        variant="ghost"
                        size="xs"
                        class="shrink-0 px-1"
                        accessibilityLabel={closePaneLabel(1)}
                        onPress={() =>
                          props.store.dispatchDockCommand({
                            type: "CLOSE_PANE",
                            edge: props.edge,
                            paneIndex: 1,
                          })
                        }
                      >
                        <Icon name="close" tone="neutral" size="xs" />
                      </Button>
                    </View>
                    <DockPaneBody store={props.store} edge={props.edge} paneIndex={1} />
                  </View>
                )}
              </If>
              <If when={paneCount() > 2}>
                {() => (
                  <ResizeHandle
                    testID={DOCK_IDS.resizeSplit(props.edge, 1)}
                    accessibilityLabel="调整第二个分屏比例"
                    orientation="horizontal"
                    valuePt={boundaryValuePt(1)}
                    minPt={boundaryMinPt(1)}
                    maxPt={boundaryMaxPt(1)}
                    stepPt={LAYOUT.cellHeightPt}
                    onChange={(valuePt) => {
                      applyBoundaryPt(1, valuePt);
                    }}
                  />
                )}
              </If>
              <If when={paneCount() > 2}>
                {() => (
                  <View
                    testID={DOCK_IDS.pane(props.edge, paneKeyForIndex(2))}
                    class="min-w-0 min-h-0 flex-col overflow-hidden"
                    style={{
                      flexGrow: paneRatio(2),
                      flexShrink: 1,
                      flexBasis: 0,
                    }}
                  >
                    <View
                      testID={DOCK_IDS.paneHeader(props.edge, paneKeyForIndex(2))}
                      class="flex-row shrink-0 items-center gap-1"
                      style={{ height: LAYOUT.topTabsHeightPt }}
                    >
                      <DockViewCapsule
                        store={props.store}
                        edge={props.edge}
                        paneIndex={2}
                        pageSignal={viewMenuPage}
                      />
                      <Button
                        testID={DOCK_IDS.paneClose(props.edge, paneKeyForIndex(2))}
                        variant="ghost"
                        size="xs"
                        class="shrink-0 px-1"
                        accessibilityLabel={closePaneLabel(2)}
                        onPress={() =>
                          props.store.dispatchDockCommand({
                            type: "CLOSE_PANE",
                            edge: props.edge,
                            paneIndex: 2,
                          })
                        }
                      >
                        <Icon name="close" tone="neutral" size="xs" />
                      </Button>
                    </View>
                    <DockPaneBody store={props.store} edge={props.edge} paneIndex={2} />
                  </View>
                )}
              </If>
            </View>
          </View>
          <If when={props.edge === "left"}>
            {() => (
              <ResizeHandle
                testID={DOCK_IDS.resize(props.edge)}
                accessibilityLabel="调整左栏宽度"
                valuePt={widthPt()}
                minPt={widthBounds().minPt}
                maxPt={widthBounds().maxPt}
                direction={1}
                onChange={applyWidthPt}
              />
            )}
          </If>
          <If when={dropZone() !== null}>
            {() => (
              <View
                testID={DOCK_IDS.dropHint(props.edge)}
                accessibilityElementsHidden
                class="absolute rounded-(--radius) border border-dashed border-primary/40 bg-primary/5"
                style={{
                  left: 0,
                  right: 0,
                  top: dropTopPt(),
                  height: dropHeight(),
                }}
              />
            )}
          </If>
        </View>
      )}
    </If>
  );
}

function DockViewCapsule(props: {
  store: AppStore;
  edge: DockEdge;
  paneIndex: number;
  pageSignal: Signal<number>;
}) {
  let capsuleRef: ViewRef | null = null;
  const slot = () => props.store.docks()[props.edge];
  const group = () => slot().group;
  const paneKey = () => paneKeyForIndex(props.paneIndex);
  const view = (): DockViewId | null => {
    return group().panes[props.paneIndex]?.id ?? null;
  };
  const title = () => (view() ? dockWidgetTitle(view() as string) : "无视图");
  const viewIds = computed(() => group().views.map((item) => item.id));
  const indexLabel = () => {
    const id = view();
    const ids = viewIds();
    const index = id ? ids.indexOf(id) : -1;
    return index >= 0 ? `${index + 1}/${ids.length}` : `0/${ids.length}`;
  };
  const menuOpen = () => {
    const menu = props.store.dockViewMenu();
    return (
      menu !== null &&
      menu.edge === props.edge &&
      menu.paneIndex === props.paneIndex
    );
  };
  const page = computed(() => paginateDockViews(viewIds(), props.pageSignal()));
  const initialPage = computed(() =>
    dockViewPageOf(viewIds(), view(), DOCK_VIEW_GRID_PAGE_SIZE),
  );
  const menuItems = (): UiGridViewMenuItem[] => {
    const current = view();
    const shownIds = new Set(group().panes.map((pane) => pane.id));
    const canOfferSplit = props.paneIndex === 0;
    const atPaneLimit = group().panes.length >= MAX_DOCK_PANES;
    const paneKey = paneKeyForIndex(props.paneIndex);
    return page().items.map((meta) => ({
      id: meta.id,
      label: meta.title,
      accessibilityLabel: `切换到 ${meta.title}`,
      selected: meta.id === current,
      testID: DOCK_IDS.gridView(props.edge, paneKey, meta.id),
      splitActionLabel: canOfferSplit ? "+分屏" : undefined,
      splitAccessibilityLabel: canOfferSplit ? `在下方分屏：${meta.title}` : undefined,
      splitDisabled:
        !canOfferSplit || atPaneLimit || shownIds.has(meta.id),
      splitTestID: DOCK_IDS.gridSplit(props.edge, paneKey, meta.id),
    }));
  };
  const menuHint = () => {
    if (props.paneIndex > 0) return "选择此分屏显示的视图";
    if (group().panes.length >= MAX_DOCK_PANES) return "已达最多 3 个分屏";
    if (group().views.length <= group().panes.length) return "暂无可分屏的其他视图";
    if (group().panes.length > 1) return "点击切换视图 · +分屏 可继续拆分至最多 3 屏";
    return "点击切换视图 · +分屏 在下方拆出第二个视图";
  };
  const handlePageChange = safeHandler((next: number) => {
    props.pageSignal.set(Math.min(page().pageCount - 1, Math.max(0, next)));
  });
  const handleOpenChange = safeHandler((open: boolean) => {
    if (open) {
      props.store.openDockViewMenu(props.edge, props.paneIndex);
      return;
    }
    const current = props.store.dockViewMenu();
    if (
      current &&
      current.edge === props.edge &&
      current.paneIndex === props.paneIndex
    ) {
      props.store.closeDockViewMenu();
    }
  });
  const handleSelect = safeHandler((id: string) => {
    props.store.switchDockView(props.edge, id, props.paneIndex);
  });
  const handleSplit = safeHandler((id: string) => {
    props.store.splitDockPane(props.edge, id);
  });
  const dragPayload = (): DockDragPayload | null => {
    const id = view();
    if (!id) return null;
    return {
      kind: "dock-view",
      view: id,
      from: props.edge,
      paneIndex: props.paneIndex,
    };
  };
  const capsuleButton = () => (
    <Button
      ref={(node: ViewRef) => {
        capsuleRef = node;
      }}
      testID={DOCK_IDS.capsule(props.edge, paneKey())}
      variant="ghost"
      size="xs"
      selected={menuOpen()}
      disabled={view() === null}
      class={`min-w-0 flex-1 flex-row items-center justify-start ${
        isTerminalIdiom ? "px-0" : "px-1"
      } ${
        isTerminalIdiom ? "gap-0" : "gap-1"
      } ${
        isTerminalIdiom
          ? ""
          : menuOpen()
            ? "bg-primary/10"
            : "bg-primary/5"
      }`}
      accessibilityLabel={view() === null ? "无视图，打开视图选单" : `${title()}，打开视图选单`}
    >
      <View class="min-w-0 flex-1 flex-row items-center gap-1">
        <Icon name="dockViews" tone="neutral" size="xs" />
        <Text
          class="min-w-0 flex-1 select-none text-xs font-semibold text-foreground"
          style={{ numberOfLines: 1 }}
        >
          {title()}
        </Text>
        <Text
          class={`shrink-0 select-none text-xs ${
            menuOpen() ? "text-foreground" : "text-muted-foreground"
          }`}
        >
          {indexLabel()}
        </Text>
        <If when={!isTerminalIdiom}>
          {() => <Icon name="expanded" tone="neutral" size="xs" />}
        </If>
      </View>
    </Button>
  );

  return (
    <View
      class="min-w-0 flex-1 flex-col justify-center"
      dragValue={dragPayload()}
      dragPreview={
        <View class="rounded-(--radius) bg-popover px-2 py-1">
          <Text class="select-none text-xs text-foreground">{title()}</Text>
        </View>
      }
    >
      <GridViewMenu
        open={menuOpen()}
        trigger={capsuleButton()}
        accessibilityLabel={`${title()} 视图选单`}
        items={menuItems()}
        page={page().page}
        pageCount={page().pageCount}
        initialPage={initialPage()}
        columns={DOCK_VIEW_GRID_COLUMNS}
        align={props.edge === "right" ? "end" : "start"}
        onPageChange={handlePageChange}
        onOpenChange={handleOpenChange}
        onSelect={handleSelect}
        onSplit={handleSplit}
        onClosed={() => capsuleRef?.focus()}
        hint={menuHint()}
        testID={DOCK_IDS.viewMenu(props.edge, paneKey())}
        prevTestID={DOCK_IDS.gridPrev(props.edge, paneKey())}
        nextTestID={DOCK_IDS.gridNext(props.edge, paneKey())}
        pageTestID={DOCK_IDS.gridPage(props.edge, paneKey())}
      />
    </View>
  );
}

interface DockTreeItem {
  id: string;
  label: string;
  children?: DockTreeItem[];
}

interface AuxRow {
  id: string;
  title: string;
  detail: string;
}

function AuxRows(props: { rows: readonly AuxRow[]; empty: string; testID?: string }) {
  return (
    <Scroll testID={props.testID} class="flex-1">
      <View class="gap-0.5">
        <If when={props.rows.length === 0}>
          {() => (
            <Text class="select-none text-xs text-muted-foreground">{props.empty}</Text>
          )}
        </If>
        <Each of={props.rows} key={(row) => row.id}>
          {(row) => (
            <View class="flex-row items-center justify-between gap-2">
              <Text
                class="shrink-0 select-none text-xs font-semibold text-foreground"
                style={{ numberOfLines: 1 }}
              >
                {row().title}
              </Text>
              <Text
                class="min-w-0 flex-1 select-text text-xs text-muted-foreground"
                style={{ numberOfLines: 1 }}
              >
                {row().detail}
              </Text>
            </View>
          )}
        </Each>
      </View>
    </Scroll>
  );
}

function DockPaneBody(props: {
  store: AppStore;
  edge: DockEdge;
  paneIndex: number;
}) {
  const paneKey = () => paneKeyForIndex(props.paneIndex);
  const view = (): DockViewId | null => {
    const group = props.store.docks()[props.edge].group;
    return group.panes[props.paneIndex]?.id ?? null;
  };
  const filter = signal("");
  const expanded = signal(["mcp", "skills"]);
  const mcpSelected = signal("mcp");

  effect(() => {
    const id = view();
    if (!id) return;
    if (!props.store.docks()[props.edge].open) return;
    if (id === "threads") void props.store.refreshThreads();
    if (id === "mcp") void props.store.listSkills();
    if (id === "files") void props.store.listProjectFiles();
  });

  const threadsItems = computed<DockTreeItem[]>(() => {
    const needle = filter().trim().toLowerCase();
    return props.store
      .threads()
      .filter((thread) => {
        if (!needle) return true;
        const title = (thread.title ?? "").toLowerCase();
        return title.includes(needle) || thread.thread_id.toLowerCase().includes(needle);
      })
      .map((thread) => ({
        id: `thread:${thread.thread_id}`,
        label: thread.title || thread.thread_id,
      }));
  });

  const mcpItems = computed<DockTreeItem[]>(() => {
    const needle = filter().trim().toLowerCase();
    const mcpChildren: DockTreeItem[] = props.store
      .mcpStatuses()
      .filter((status) => {
        if (!needle) return true;
        return (
          status.server_id.toLowerCase().includes(needle) ||
          MCP_PANEL_LABEL[classifyMcpState(status)].includes(needle)
        );
      })
      .map((status) => ({
        id: `mcp:${status.server_id}`,
        label: `${status.server_id} · ${MCP_PANEL_LABEL[classifyMcpState(status)]}`,
      }));
    const skillChildren: DockTreeItem[] = props.store
      .completionSkills()
      .filter((skill) => {
        if (!needle) return true;
        return (
          skill.name.toLowerCase().includes(needle) ||
          (skill.description ?? "").toLowerCase().includes(needle)
        );
      })
      .map((skill) => ({
        id: `skill:${skill.name}`,
        label: `$${skill.name} · ${(skill.description ?? "").split("\n")[0]}`,
      }));
    const items: DockTreeItem[] = [];
    if (mcpChildren.length > 0) items.push({ id: "mcp", label: "MCP", children: mcpChildren });
    if (skillChildren.length > 0) {
      items.push({ id: "skills", label: "Skills", children: skillChildren });
    }
    return items;
  });

  const outlineRows = computed<AuxRow[]>(() =>
    props.store
      .transcript()
      .filter(
        (item) =>
          (item.role === "user" || item.role === "assistant") &&
          item.text.trim().length > 0,
      )
      .map((item) => ({
        id: item.id,
        title: item.role === "user" ? "用户" : "回复",
        detail: item.text.trim().split("\n")[0] ?? "",
      })),
  );

  const taskRows = computed<AuxRow[]>(() => {
    const threadId = props.store.thread().thread_id;
    return props.store.followUpsFor(threadId).map((item) => ({
      id: item.id,
      title: "排队",
      detail: (item.text || item.content || "").trim().split("\n")[0] ?? "",
    }));
  });

  const logRows = computed<AuxRow[]>(() =>
    props.store
      .transcript()
      .filter(
        (item) =>
          item.role === "tool" || item.role === "system" || item.role === "epoch",
      )
      .map((item) => {
        const title =
          item.role === "tool"
            ? item.wireName || item.title || "tool"
            : item.role === "system"
              ? "system"
              : (item.epochKind ?? "epoch");
        const detail =
          item.role === "tool"
            ? `${item.status ?? "planned"}${
                item.durationMs !== undefined ? ` · ${Math.round(item.durationMs)}ms` : ""
              }`
            : item.text.trim().split("\n")[0] ?? "";
        return { id: item.id, title, detail };
      }),
  );

  const diffRows = computed<AuxRow[]>(() =>
    flattenTraceNodes(buildTraceTree(props.store.rawFacts()))
      .filter((node) => node.kind === "tool_call" || node.kind === "llm_call")
      .map((node) => {
        const model = traceDiffModel(node);
        return {
          id: node.id,
          title: model.title,
          detail: `${model.language} · -${model.oldValue.split("\n").length} +${model.newValue.split("\n").length}`,
        };
      })
      .filter((row) => row.detail.length > 0),
  );

  return (
    <View class="flex-1 flex-col">
      <If when={view() === "threads"}>
        {() => (
          <View testID={DOCK_IDS.threads(props.edge)} class="flex-1 flex-col gap-1">
            <Input
              testID={DOCK_IDS.filter(props.edge, paneKey())}
              value={filter()}
              placeholder="筛选会话…"
              onChange={({ value }) => filter.set(value)}
            />
            <TreeView
              testID={DOCK_IDS.threadsTree(props.edge)}
              items={threadsItems()}
              selected={`thread:${props.store.thread().thread_id}`}
              accessibilityLabel="会话列表"
              onItemPress={(id) => {
                const threadId = id.startsWith("thread:") ? id.slice(7) : id;
                void props.store.switchThread(threadId);
              }}
              empty={<Text class="text-xs text-muted-foreground">暂无会话</Text>}
            />
          </View>
        )}
      </If>

      <If when={view() === "mcp"}>
        {() => (
          <View testID={DOCK_IDS.mcp(props.edge)} class="flex-1 flex-col gap-1">
            <Input
              testID={DOCK_IDS.filter(props.edge, paneKey())}
              value={filter()}
              placeholder="筛选 MCP 与技能…"
              onChange={({ value }) => filter.set(value)}
            />
            <TreeView
              testID={DOCK_IDS.mcpTree(props.edge)}
              items={mcpItems()}
              expanded={expanded()}
              selected={mcpSelected()}
              accessibilityLabel="MCP 与技能"
              onExpandedChange={(ids) => expanded.set(ids)}
              onSelectedChange={(id) => mcpSelected.set(id)}
              empty={<Text class="text-xs text-muted-foreground">暂无 MCP 或技能</Text>}
            />
          </View>
        )}
      </If>

      <If when={view() === "inspect"}>
        {() => (
          <View testID={DOCK_IDS.inspect(props.edge)} class="flex-1 flex-col gap-1">
            <View class="flex-row items-center justify-between gap-2">
              <Text class="select-none text-xs font-semibold text-foreground">Inspect 摘要</Text>
              <Button
                testID={DOCK_IDS.inspectOpen}
                label="打开全屏 Inspect"
                variant="ghost"
                size="xs"
                onPress={() =>
                  props.store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" })
                }
              />
            </View>
            <InspectorRow label="状态" value={THREAD_STATUS_LABEL[props.store.thread().status]} />
            <InspectorRow
              label="模型"
              value={
                props.store.activeEpoch()?.model_id ??
                props.store.models()?.default_model_id ??
                "—"
              }
            />
            <InspectorRow
              label="待决策"
              value={String(props.store.pendingDecisions().length)}
            />
            <InspectorRow
              label="活动 Surface"
              value={String(props.store.surfaces().length)}
            />
            <InspectorRow
              label="对话条目"
              value={String(props.store.transcript().length)}
            />
          </View>
        )}
      </If>

      <If when={view() === "surface"}>
        {() => (
          <View testID={DOCK_IDS.surface(props.edge)} class="flex-1 flex-col gap-1">
            <If when={props.store.surfaces().length === 0}>
              {() => (
                <Text class="select-none text-xs text-muted-foreground">
                  暂无活动 Surface
                </Text>
              )}
            </If>
            <Each of={props.store.surfaces()} key={(surface) => surface.surface_id}>
              {(surface) => (
                <FacetSurface tone="primary" elevation="well" gap="compact">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="surface" tone="primary" size="xs" />
                    <Text
                      class="select-none text-xs font-semibold text-foreground"
                      style={{ numberOfLines: 1 }}
                    >
                      {surface().title || surface().kind}
                    </Text>
                  </View>
                  <Text
                    class="select-text text-xs text-muted-foreground"
                    style={{ numberOfLines: 2 }}
                  >
                    {surface().state_text || surface().fallback_text}
                  </Text>
                </FacetSurface>
              )}
            </Each>
          </View>
        )}
      </If>

      <If when={view() === "btw"}>
        {() => (
          <FacetSurface tone="skill" elevation="well" gap="roomy" class="flex-1">
            <View testID={DOCK_IDS.btw(props.edge)} class="gap-1">
              <View class="flex-row items-center gap-1.5">
                <Icon name="branch" tone="skill" size="xs" />
                <Text class="select-none text-xs font-semibold text-skill">btw 旁路槽位</Text>
              </View>
              <Text class="select-none text-xs text-muted-foreground">
                预留旁路分支视图，后续接入
              </Text>
            </View>
          </FacetSurface>
        )}
      </If>

      <If when={view() === "files"}>
        {() => (
          <AuxRows
            testID={DOCK_IDS.files(props.edge)}
            rows={props.store.completionFiles().map((file) => ({
              id: file.path,
              title: "文件",
              detail: file.path,
            }))}
            empty="暂无项目文件"
          />
        )}
      </If>

      <If when={view() === "outline"}>
        {() => (
          <AuxRows
            testID={DOCK_IDS.outline(props.edge)}
            rows={outlineRows()}
            empty="暂无会话大纲"
          />
        )}
      </If>

      <If when={view() === "tasks"}>
        {() => (
          <View testID={DOCK_IDS.tasks(props.edge)} class="flex-1 flex-col gap-1">
            <If when={props.store.taskHeartbeat() !== null}>
              {() => (
                <Text class="select-none text-xs text-muted-foreground">
                  {`运行阶段：${props.store.taskHeartbeat()?.phase ?? ""}`}
                </Text>
              )}
            </If>
            <AuxRows rows={taskRows()} empty="暂无排队任务" />
          </View>
        )}
      </If>

      <If when={view() === "logs"}>
        {() => (
          <AuxRows
            testID={DOCK_IDS.logs(props.edge)}
            rows={logRows()}
            empty="暂无日志"
          />
        )}
      </If>

      <If when={view() === "diffs"}>
        {() => (
          <AuxRows
            testID={DOCK_IDS.diffs(props.edge)}
            rows={diffRows()}
            empty="暂无差异摘要"
          />
        )}
      </If>

      <If when={view() === null}>
        {() => (
          <View
            testID={DOCK_IDS.empty(props.edge)}
            class="flex-1 items-center justify-center px-2"
          >
            <Text class="select-none text-xs text-muted-foreground">
              此栏暂无视图，可从命令面板添加
            </Text>
          </View>
        )}
      </If>
    </View>
  );
}

function InspectorRow(props: { label: string; value: string }) {
  return (
    <View class="flex-row items-center justify-between gap-2">
      <Text class="select-none text-xs text-muted-foreground">{props.label}</Text>
      <Text
        class="select-text text-xs font-semibold text-foreground"
        style={{ numberOfLines: 1 }}
      >
        {props.value}
      </Text>
    </View>
  );
}

// ~keep 主舞台外侧边缘落点：拖拽悬停显示低对比虚线带，落入即通过同一 MOVE_VIEW 指令自动打开对应 Slot 并停靠。
export function DockStageDropZone(props: {
  store: AppStore;
  children?: JSX.Element;
}) {
  const stageZone = signal<"stageLeft" | "stageRight" | null>(null);
  const stageWidthPt = signal(0);
  const handleStageOver = safeHandler(
    (event: { value: unknown; x: number; y: number; width: number; height: number }) => {
      const payload = parseDockDragPayload(event.value);
      if (!payload) {
        stageZone.set(null);
        return;
      }
      stageWidthPt.set(event.width);
      const zone = resolveStageDropZone(event.x, event.width);
      const command = zone ? resolveDockDropCommand(props.store.docks(), payload, { zone }) : null;
      stageZone.set(command ? zone : null);
    },
  );
  const handleStageLeave = safeHandler(() => {
    stageZone.set(null);
  });
  const handleStageDrop = safeHandler(
    (event: { value: unknown; x: number; y: number; width: number; height: number }) => {
      const payload = parseDockDragPayload(event.value);
      stageZone.set(null);
      if (!payload) return;
      const zone = resolveStageDropZone(event.x, event.width);
      if (!zone) return;
      const command = resolveDockDropCommand(props.store.docks(), payload, { zone });
      if (command) props.store.dispatchDockCommand(command);
    },
  );
  const bandWidth = () => Math.floor(stageWidthPt() * 0.2);
  return (
    <View
      testID={DOCK_STAGE_IDS.root}
      class="relative flex-1"
      canDrop={(value) => parseDockDragPayload(value) !== null}
      onDragOver={handleStageOver}
      onDragLeave={handleStageLeave}
      onDrop={handleStageDrop}
    >
      {props.children}
      <If when={stageZone() !== null}>
        {() => (
          <View
            testID={DOCK_STAGE_IDS.hint(stageZone() ?? "")}
            accessibilityElementsHidden
            class="absolute rounded-(--radius) border border-dashed border-primary/40 bg-primary/5"
            style={{
              top: 0,
              bottom: 0,
              width: bandWidth(),
              left: stageZone() === "stageLeft" ? 0 : Math.max(0, stageWidthPt() - bandWidth()),
            }}
          />
        )}
      </If>
    </View>
  );
}
