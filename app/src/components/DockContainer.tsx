// ~keep
// 可换挂左右 Dock 容器：默认左 Threads / MCP & Skills，右 Inspect 摘要 / Active Surface，预留 btw 槽位；<86 列自动折叠保主栏最小宽度。

import { computed, effect, signal, Text, View } from "nsh";
import { DOCK_MIN_COLS } from "../navigation";
import { THREAD_STATUS_LABEL, type AppStore } from "../store";
import {
  Button,
  Icon,
  Input,
  LAYOUT,
  TreeView,
} from "../ui";
import { dockWidgetMeta, widgetsForEdge } from "./dockWidgets";
import { classifyMcpState, MCP_PANEL_LABEL, MCP_PANEL_TONE } from "./mcpState";

export const DOCK_IDS = {
  root: (edge: string) => `dock-${edge}`,
  title: (edge: string) => `dock-title-${edge}`,
  swap: (edge: string) => `dock-swap-${edge}`,
  close: (edge: string) => `dock-close-${edge}`,
  widget: (edge: string, widgetId: string) => `dock-widget-${edge}-${widgetId}`,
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

  const widgetId = () => props.store.docks()[props.edge].widget;
  const visible = () =>
    props.store.docks()[props.edge].open &&
    props.store.viewportCols() >= DOCK_MIN_COLS;
  const widgetTitle = () => dockWidgetMeta(widgetId())?.title ?? widgetId();

  effect(() => {
    if (!visible()) return;
    const id = widgetId();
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

  const activeWidget = () => props.store.docks()[props.edge].widget;
  const switchWidgets = () => {
    const edgeWidgets = widgetsForEdge(props.edge);
    const active = activeWidget();
    if (edgeWidgets.some((widget) => widget.id === active)) return edgeWidgets;
    const activeMeta = dockWidgetMeta(active);
    return activeMeta ? [activeMeta, ...edgeWidgets] : edgeWidgets;
  };
  const switchLabel = (id: string, title: string): string => {
    if (id === "threads") return "会话";
    if (id === "mcpSkills") return "MCP";
    if (id === "inspectSummary") return "摘要";
    if (id === "activeSurface") return "视图";
    if (id === "btwBranch") return "btw";
    return title;
  };

  return (
    <If when={visible()}>
      {() => (
        <View
          testID={DOCK_IDS.root(props.edge)}
          class="flex-col border-border"
          style={{
            width: LAYOUT.cellWidthPt * 28,
            borderLeftWidth: props.edge === "right" ? 1 : 0,
            borderRightWidth: props.edge === "left" ? 1 : 0,
          }}
        >
          {/* ~keep 外框保持无填色以保留 TUI 边栏分割线，内层单独填充 sidebar Surface。 */}
          <View class="flex-1 flex-col gap-1 bg-sidebar px-2 py-1">
            <View class="flex-row items-center justify-between gap-1">
              <View class="flex-1 flex-row items-center gap-0.5 overflow-hidden">
                <Each of={switchWidgets()} key={(widget) => widget.id}>
                  {(widget) => (
                    <If
                      when={widget().id === activeWidget()}
                      else={
                        <Button
                          testID={DOCK_IDS.widget(props.edge, widget().id)}
                          variant="ghost"
                          size="xs"
                          label={switchLabel(widget().id, widget().title)}
                          onPress={() =>
                            props.store.setDockWidget(props.edge, widget().id)
                          }
                        />
                      }
                    >
                      {() => (
                        <Text
                          testID={DOCK_IDS.title(props.edge)}
                          class="select-none text-xs font-semibold text-primary"
                          style={{ numberOfLines: 1 }}
                        >
                          {widgetTitle()}
                        </Text>
                      )}
                    </If>
                  )}
                </Each>
              </View>
              <View class="flex-row items-center gap-0.5">
              <Button
                testID={DOCK_IDS.swap(props.edge)}
                variant="ghost"
                size="xs"
                accessibilityLabel="左右槽换挂"
                onPress={() => props.store.swapDocks()}
              >
                <Icon name="swap" tone="primary" size="xs" />
              </Button>
              <Button
                testID={DOCK_IDS.close(props.edge)}
                variant="ghost"
                size="xs"
                accessibilityLabel="收起边栏"
                onPress={() => props.store.toggleDock(props.edge)}
              >
                <Icon name="error" tone="neutral" size="xs" />
              </Button>
              </View>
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
