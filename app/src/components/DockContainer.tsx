// ~keep
// 左右 Dock 容器：页签归属由状态机 pages 决定；可见页签按运行时测得宽度溢出为「更多(N)」菜单，内侧分隔条可拖拽/键盘调宽，空间不足时仅隐藏并保留打开意图。

import { computed, effect, signal, Text, View } from "nsh";
import {
  canShowDocks,
  clampDockWidthCols,
  DOCK_MAX_WIDTH_COLS,
  DOCK_MIN_WIDTH_COLS,
  type DockWidget,
} from "../navigation";
import { THREAD_STATUS_LABEL, type AppStore } from "../store";
import {
  Button,
  Icon,
  Input,
  LAYOUT,
  Menu,
  ResizeHandle,
  TreeView,
} from "../ui";
import { dockWidgetMeta, fitDockTabs } from "./dockWidgets";
import { classifyMcpState, MCP_PANEL_LABEL, MCP_PANEL_TONE } from "./mcpState";

export const DOCK_IDS = {
  root: (edge: string) => `dock-${edge}`,
  title: (edge: string) => `dock-title-${edge}`,
  move: (edge: string) => `dock-move-${edge}`,
  close: (edge: string) => `dock-close-${edge}`,
  tabs: (edge: string) => `dock-tabs-${edge}`,
  widget: (edge: string, widgetId: string) => `dock-widget-${edge}-${widgetId}`,
  more: (edge: string) => `dock-more-${edge}`,
  moreItem: (widgetId: string) => `dock-more-item-${widgetId}`,
  resize: (edge: string) => `dock-resize-${edge}`,
  threads: (edge: string) => `dock-threads-${edge}`,
  filter: (edge: string) => `dock-filter-${edge}`,
  threadsTree: (edge: string) => `dock-threads-tree-${edge}`,
  mcp: (edge: string) => `dock-mcp-${edge}`,
  mcpTree: (edge: string) => `dock-mcp-tree-${edge}`,
  inspect: (edge: string) => `dock-inspect-${edge}`,
  surface: (edge: string) => `dock-surface-${edge}`,
  btw: (edge: string) => `dock-btw-${edge}`,
} as const;

interface DockTreeItem {
  id: string;
  label: string;
  children?: DockTreeItem[];
}

export function DockContainer(props: { store: AppStore; edge: "left" | "right" }) {
  const filter = signal("");
  const expanded = signal(["mcp", "skills"]);
  const tabsAvailPt = signal(0);
  const overflowOpen = signal(false);

  const slot = () => props.store.docks()[props.edge];
  const pages = () => slot().pages;
  const activeWidget = (): DockWidget | null =>
    slot().activeWidget ?? pages()[0] ?? null;
  const activeId = () => activeWidget() ?? "";
  const visible = () =>
    slot().open && canShowDocks(props.store.nav().context);
  const widgetTitle = () => dockWidgetMeta(activeId())?.title ?? activeId();
  const moveLabel = () => (props.edge === "left" ? "移至右栏" : "移至左栏");
  const moveIcon = () => (props.edge === "left" ? "moveRight" : "moveLeft");

  effect(() => {
    if (!visible()) return;
    const id = activeId();
    if (id === "threads") void props.store.refreshThreads();
    if (id === "mcpSkills") void props.store.listSkills();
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

  // ~keep 可见页签数由运行时测得的页签行宽度决定；当前页落入溢出时由「更多」菜单承担选择。
  const tabFit = computed(() => fitDockTabs(pages(), tabsAvailPt()));

  const widthBounds = () => {
    const viewportCols = props.store.nav().context.viewportCols;
    const minPt =
      clampDockWidthCols(DOCK_MIN_WIDTH_COLS, viewportCols) * LAYOUT.cellWidthPt;
    const maxPt = Math.max(
      minPt,
      clampDockWidthCols(DOCK_MAX_WIDTH_COLS, viewportCols) * LAYOUT.cellWidthPt,
    );
    return { minPt, maxPt };
  };
  const widthPt = () => {
    const { minPt, maxPt } = widthBounds();
    return Math.min(maxPt, Math.max(minPt, props.store.dockWidths()[props.edge] * LAYOUT.cellWidthPt));
  };
  const applyWidthPt = (nextPt: number) => {
    props.store.setDockWidth(props.edge, Math.round(nextPt / LAYOUT.cellWidthPt));
  };

  return (
    <If when={visible()}>
      {() => (
        <View
          testID={DOCK_IDS.root(props.edge)}
          class="flex-row border-border"
          style={{ width: widthPt() }}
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
          <View class="flex-1 flex-col gap-1 bg-sidebar px-2 py-1">
            <View class="flex-row items-center justify-between gap-1">
              <Text
                testID={DOCK_IDS.title(props.edge)}
                class="min-w-0 flex-1 select-none text-xs font-semibold text-primary"
                style={{ numberOfLines: 1 }}
              >
                {widgetTitle()}
              </Text>
              <View class="flex-row shrink-0 items-center gap-0.5">
                <Button
                  testID={DOCK_IDS.move(props.edge)}
                  variant="ghost"
                  size="xs"
                  accessibilityLabel={moveLabel()}
                  onPress={() => props.store.moveDockPage(props.edge)}
                >
                  <View class="flex-row items-center gap-0.5">
                    <Icon name={moveIcon()} tone="neutral" size="xs" />
                    <Text class="select-none text-xs text-muted-foreground">
                      {moveLabel()}
                    </Text>
                  </View>
                </Button>
                <Button
                  testID={DOCK_IDS.close(props.edge)}
                  variant="ghost"
                  size="xs"
                  accessibilityLabel={props.edge === "left" ? "关闭左栏" : "关闭右栏"}
                  onPress={() => props.store.closeDock(props.edge)}
                >
                  <Icon name="close" tone="neutral" size="xs" />
                </Button>
              </View>
            </View>

            <View
              testID={DOCK_IDS.tabs(props.edge)}
              class="flex-row items-center gap-0.5"
              style={{ overflow: "hidden" }}
              onLayout={(event) => tabsAvailPt.set(event.bounds.size.width)}
            >
              <Each of={tabFit().visiblePages} key={(widget) => widget}>
                {(widget) => (
                  <Button
                    testID={DOCK_IDS.widget(props.edge, widget())}
                    variant="ghost"
                    size="xs"
                    selected={widget() === activeId()}
                    class={widget() === activeId() ? "bg-accent font-semibold" : undefined}
                    label={dockWidgetMeta(widget())?.tabLabel ?? widget()}
                    onPress={() => props.store.setDockWidget(props.edge, widget())}
                  />
                )}
              </Each>
              <If when={tabFit().overflowPages.length > 0}>
                {() => (
                  <Menu
                    accessibilityLabel="更多页签"
                    open={overflowOpen()}
                    onOpenChange={(open) => overflowOpen.set(open)}
                    onSelect={(id) => props.store.setDockWidget(props.edge, id)}
                    items={tabFit().overflowPages.map((widget) => ({
                      id: widget,
                      label: dockWidgetMeta(widget)?.tabLabel ?? widget,
                      selected: widget === activeId(),
                      testID: DOCK_IDS.moreItem(widget),
                    }))}
                    trigger={
                      <Button
                        testID={DOCK_IDS.more(props.edge)}
                        variant="ghost"
                        size="xs"
                        selected={overflowOpen()}
                        label={`更多(${tabFit().overflowPages.length})`}
                        accessibilityLabel={`更多页签 ${tabFit().overflowPages.length} 个`}
                      />
                    }
                  />
                )}
              </If>
            </View>

          <If when={activeWidget() === "threads"}>
            {() => (
              <View testID={DOCK_IDS.threads(props.edge)} class="flex-1 gap-1">
                <Input
                  testID={DOCK_IDS.filter(props.edge)}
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

          <If when={activeWidget() === "mcpSkills"}>
            {() => (
              <View testID={DOCK_IDS.mcp(props.edge)} class="flex-1 gap-1">
                <Input
                  testID={DOCK_IDS.filter(props.edge)}
                  value={filter()}
                  placeholder="筛选 MCP 与技能…"
                  onChange={({ value }) => filter.set(value)}
                />
                <TreeView
                  testID={DOCK_IDS.mcpTree(props.edge)}
                  items={mcpItems()}
                  expanded={expanded()}
                  accessibilityLabel="MCP 与技能"
                  onExpandedChange={(ids) => expanded.set(ids)}
                  empty={<Text class="text-xs text-muted-foreground">暂无 MCP 或技能</Text>}
                />
              </View>
            )}
          </If>

          <If when={activeWidget() === "inspectSummary"}>
            {() => (
              <View testID={DOCK_IDS.inspect(props.edge)} class="flex-1 gap-1">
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

          <If when={activeWidget() === "activeSurface"}>
            {() => (
              <View testID={DOCK_IDS.surface(props.edge)} class="flex-1 gap-1">
                <If when={props.store.surfaces().length === 0}>
                  {() => (
                    <Text class="select-none text-xs text-muted-foreground">
                      暂无活动 Surface
                    </Text>
                  )}
                </If>
                <Each of={props.store.surfaces()} key={(surface) => surface.surface_id}>
                  {(surface) => (
                    <View class="gap-0.5 rounded-(--radius) bg-surface-code px-1.5 py-1">
                      <Text
                        class="select-none text-xs font-semibold text-foreground"
                        style={{ numberOfLines: 1 }}
                      >
                        {surface().title || surface().kind}
                      </Text>
                      <Text
                        class="select-text text-xs text-muted-foreground"
                        style={{ numberOfLines: 2 }}
                      >
                        {surface().state_text || surface().fallback_text}
                      </Text>
                    </View>
                  )}
                </Each>
              </View>
            )}
          </If>

          <If when={activeWidget() === "btwBranch"}>
            {() => (
              <View testID={DOCK_IDS.btw(props.edge)} class="flex-1 gap-1">
                <View class="flex-row items-center gap-1.5">
                  <Icon name="branch" tone="skill" size="xs" />
                  <Text class="select-none text-xs font-semibold text-skill">btw 旁路槽位</Text>
                </View>
                <Text class="select-none text-xs text-muted-foreground">
                  预留旁路分支视图，后续接入
                </Text>
              </View>
            )}
          </If>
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
        </View>
      )}
    </If>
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
