// ~keep
// C1 按需 1 行 TopTabs：S1_Start/S2_Conversation 0 行隐藏，S3_Inspect 展开 3 子页 Tabs 与返回对话动作。

import { computed, Text, View } from "nsh";
import { isTopTabsVisible, type InspectTab } from "../navigation";
import type { AppStore } from "../store";
import { Button, Icon, LAYOUT, Tabs, type UiTabItem } from "../ui";

export const TOP_TABS_IDS = {
  root: "top-tabs",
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
  const visible = computed(() =>
    isTopTabsVisible({ screen: props.store.nav().screen }),
  );
  const selectedId = computed(() => props.store.inspectTab());

  return (
    <If when={visible()}>
      {() => (
        <View
          testID={TOP_TABS_IDS.root}
          class="flex-row items-center gap-2 border-b border-border bg-surface-code px-2"
          style={{ height: LAYOUT.topTabsHeightPt }}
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
  );
}
