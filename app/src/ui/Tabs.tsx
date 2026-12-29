// ~keep
// 受控标签栏薄壳：包裹 nsh/base Tabs + Tab，落实 1A（选中态用高亮色带 + 加粗前景，不叠左侧竖条）。

import { platform, Text } from "nsh";
import { Tab as BaseTab, Tabs as BaseTabs } from "nsh/base";
import { MOTION_CLASSES } from "./motion";
import { safeHandler, type HandlerErrorSink } from "./safe";

export const TABS_IDS = {
  tab: (id: string) => `tab-${id}`,
} as const;

export interface UiTabItem {
  readonly id: string;
  readonly label: string;
  readonly disabled?: boolean;
  readonly testID?: string;
}

export interface UiTabsProps {
  items: readonly UiTabItem[];
  selectedId: string;
  accessibilityLabel?: string;
  testID?: string;
  class?: string;
  onSelect: (id: string) => void;
  onError?: HandlerErrorSink;
}

export function Tabs(props: UiTabsProps) {
  const isTerminal = platform.idiom === "terminal";
  return (
    <BaseTabs
      testID={props.testID}
      orientation="horizontal"
      accessibilityLabel={props.accessibilityLabel ?? "视图标签"}
      indicatorClass={
        isTerminal
          ? "inset-y-0.5 rounded-(--radius) bg-primary/20"
          : "inset-y-0.5 rounded-(--radius) bg-accent"
      }
      class={`flex-row items-center gap-1 ${props.class ?? ""}`}
    >
      <Each of={props.items} key={(item) => item.id}>
        {(item) => {
          const isSelected = () => item().id === props.selectedId;
          const handleSelect = safeHandler(() => {
            if (item().disabled) return;
            props.onSelect(item().id);
          }, props.onError);
          return (
            <BaseTab
              testID={item().testID ?? TABS_IDS.tab(item().id)}
              selected={isSelected()}
              disabled={item().disabled}
              class={`rounded-(--radius) px-2 py-0.5 focus-visible:outline-2 focus-visible:outline-ring ${
                isTerminal
                  ? "selected:bg-primary/20 selected:font-bold"
                  : "selected:bg-accent selected:font-bold"
              } ${MOTION_CLASSES.hoverSurface}`}
              onPress={handleSelect}
            >
              <Text
                class={
                  isSelected()
                    ? isTerminal
                      ? "select-none text-xs font-bold text-foreground"
                      : "select-none text-xs font-bold text-primary"
                    : "select-none text-xs text-muted-foreground"
                }
              >
                {item().label}
              </Text>
            </BaseTab>
          );
        }}
      </Each>
    </BaseTabs>
  );
}
