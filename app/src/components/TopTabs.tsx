// ~keep
// C1 顶栏：按 headerMode 统一渲染；TUI S1/S2 隐藏，Web/GUI S1/S2 为极简顶栏，S3 为 Inspect Tabs。

import { computed, platform, Text, View } from "nsh";
import { canShowDocks, headerModeFor, type InspectTab } from "../navigation";
import type { AppStore } from "../store";
import { Button, chromeBarHeightPt, Icon, Tabs, type UiTabItem } from "../ui";

export const TOP_TABS_IDS = {
  root: "top-tabs",
  minimal: "top-tabs-minimal",
  breadcrumb: "top-tabs-breadcrumb",
  dockLeft: "top-tabs-dock-left",
  dockRight: "top-tabs-dock-right",
  inspectEntry: "top-tabs-inspect-entry",
  tabs: "inspect-tabs",
  hint: "inspect-tab-hint",
  back: "top-tabs-back",
  tab: (id: string) => `inspect-tab-${id}`,
} as const;

const INSPECT_TABS: readonly UiTabItem[] = Object.freeze([
  { id: "traceAndDiff", label: "轨迹与变更", testID: TOP_TABS_IDS.tab("traceAndDiff") },
  { id: "payloadViewer", label: "载荷 JSON", testID: TOP_TABS_IDS.tab("payloadViewer") },
  { id: "compare", label: "并排对比", testID: TOP_TABS_IDS.tab("compare") },
]);

export function TopTabs(props: { store: AppStore }) {
  const isTerminal = platform.idiom === "terminal";
  const barHeight = chromeBarHeightPt(isTerminal);
  const mode = computed(() =>
    headerModeFor(props.store.nav().context.surface, props.store.nav().screen),
  );
  const selectedId = computed(() => props.store.inspectTab());
  const dockVisible = (edge: "left" | "right"): boolean =>
    props.store.nav().screen !== "S3_Inspect" &&
    props.store.docks()[edge].open &&
    canShowDocks(props.store.nav().context);
  const dockSelectedClass = (edge: "left" | "right"): string | undefined =>
    dockVisible(edge) ? "bg-accent font-semibold" : undefined;

  return (
    <If
      when={mode() === "minimal"}
      else={
        <If when={mode() === "inspectTabs"}>
          {() => (
            <View
              testID={TOP_TABS_IDS.root}
              // ~keep W8：TUI 同节点不混写 bg-* 与 border-*，仅 Web/GUI 保留底分割线。
              class={`flex-row items-center gap-2 bg-surface-code px-2 ${
                isTerminal ? "" : "border-b border-border"
              }`}
              style={{ height: barHeight }}
            >
              <View class="flex-row items-center gap-1.5">
                <Icon name="brand" tone="primary" size="xs" />
                <Text class="select-none text-xs font-semibold text-foreground">Inspect</Text>
              </View>
              <View class="flex-1">
                <Tabs
                  testID={TOP_TABS_IDS.tabs}
                  items={INSPECT_TABS}
                  selectedId={selectedId()}
                  accessibilityLabel="Inspect 视图标签"
                  onSelect={(id) => props.store.setInspectTab(id as InspectTab)}
                />
              </View>
              <Text
                testID={TOP_TABS_IDS.hint}
                class="select-none text-xs text-muted-foreground"
                style={{ numberOfLines: 1 }}
              >
                Alt+1/2/3
              </Text>
              <Button
                testID={TOP_TABS_IDS.back}
                label="返回对话"
                variant="ghost"
                size="sm"
                onPress={() => props.store.dispatchNav({ type: "CLOSE_INSPECT" })}
              />
            </View>
          )}
        </If>
      }
    >
      {() => (
        <View
          testID={TOP_TABS_IDS.minimal}
          class="flex-row items-center gap-2 border-b border-border bg-surface-code px-3"
          style={{ height: barHeight }}
        >
          <View
            testID={TOP_TABS_IDS.breadcrumb}
            class="min-w-0 flex-1 flex-row items-center gap-1.5 overflow-hidden"
          >
            <Icon name="brand" tone="primary" size="xs" />
            <Text class="select-none text-xs font-semibold text-foreground">xylitol</Text>
            <Text
              class="select-none text-xs text-muted-foreground"
              style={{ numberOfLines: 1 }}
            >
              {`/ ${props.store.project().name}`}
            </Text>
          </View>
          <View class="flex-row shrink-0 items-center gap-0.5">
            <Button
              testID={TOP_TABS_IDS.dockLeft}
              variant="ghost"
              size="xs"
              selected={dockVisible("left")}
              class={dockSelectedClass("left")}
              accessibilityLabel="切换左栏"
              onPress={() => props.store.toggleDock("left")}
            >
              <View class="flex-row items-center gap-0.5">
                <Icon
                  name={dockVisible("left") ? "dockLeftOpen" : "dockLeft"}
                  tone="primary"
                  size="xs"
                />
                <Text class="select-none text-xs text-foreground">左栏</Text>
              </View>
            </Button>
            <Button
              testID={TOP_TABS_IDS.dockRight}
              variant="ghost"
              size="xs"
              selected={dockVisible("right")}
              class={dockSelectedClass("right")}
              accessibilityLabel="切换右栏"
              onPress={() => props.store.toggleDock("right")}
            >
              <View class="flex-row items-center gap-0.5">
                <Icon
                  name={dockVisible("right") ? "dockRightOpen" : "dockRight"}
                  tone="primary"
                  size="xs"
                />
                <Text class="select-none text-xs text-foreground">右栏</Text>
              </View>
            </Button>
            <Button
              testID={TOP_TABS_IDS.inspectEntry}
              variant="ghost"
              size="xs"
              accessibilityLabel="打开 Inspect"
              onPress={() => props.store.dispatchNav({ type: "OPEN_INSPECT" })}
            >
              <View class="flex-row items-center gap-0.5">
                <Icon name="mcp" tone="primary" size="xs" />
                <Text class="select-none text-xs text-foreground">Inspect</Text>
              </View>
            </Button>
          </View>
        </View>
      )}
    </If>
  );
}
