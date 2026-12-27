// ~keep
// S1/S2 共用补全候选列表：按视口高度裁剪可见行并随选中项滚动窗口，避免长候选覆盖底部提示行。

import { computed, Text, View, windowSize } from "nsh";
import type { CompletionRow } from "./completion";
import { completionWindow } from "./composerShared";
import {
  Button,
  Icon,
  TONE_CLASSES,
} from "../ui";
import { completionIcon, completionKindLabel } from "./completion";

export interface CompletionMenuProps {
  rows: () => CompletionRow[];
  selectedIndex: () => number;
  itemTestID: (key: string) => string;
  testID: string;
  onSelect: (index: number) => void;
  onAccept: (row: CompletionRow, index: number) => void;
}

export function CompletionMenu(props: CompletionMenuProps) {
  const maxRows = computed(() =>
    Math.max(4, Math.min(8, Math.floor(windowSize().height / 16) - 16)),
  );
  const visible = computed(() =>
    completionWindow(props.rows(), props.selectedIndex(), maxRows()),
  );
  const total = computed(() => props.rows().length);
  const first = computed(() => visible().start + 1);
  const last = computed(() =>
    Math.min(total(), visible().start + visible().rows.length),
  );

  return (
    <View testID={props.testID} class="gap-0.5 rounded-(--radius) bg-popover p-1">
      <View class="flex-row items-center justify-between gap-2 px-1">
        <Text class="select-none text-xs text-muted-foreground">
          {total() > visible().rows.length
            ? `补全候选 ${first()}–${last()} / ${total()} · /命令 · @文件 · $技能`
            : "补全候选 · /命令 · @文件 · $技能"}
        </Text>
        <Text class="select-none text-xs text-muted-foreground">
          ↑↓ 选择 · Tab/Enter 采纳 · Esc 关闭
        </Text>
      </View>
      <Each of={visible().rows} key={(row) => row.key}>
        {(row, localIndex) => {
          const globalIndex = () => visible().start + localIndex();
          return (
            <Button
              testID={props.itemTestID(row().key)}
              variant="ghost"
              selected={props.selectedIndex() === globalIndex()}
              class={`w-full flex-row items-center justify-between rounded-(--radius) px-2 py-1 selected:bg-accent selected:font-semibold ${
                props.selectedIndex() === globalIndex() ? "bg-accent font-semibold" : ""
              }`}
              accessibilityLabel={`${row().label} ${row().description}`}
              onPress={() => {
                props.onSelect(globalIndex());
                props.onAccept(row(), globalIndex());
              }}
            >
              <View class="flex-row items-center gap-1.5">
                <Icon
                  name={completionIcon(row().tone)}
                  tone={row().tone}
                  size="xs"
                />
                <Text
                  class={`select-none text-xs font-semibold ${TONE_CLASSES[row().tone].text}`}
                >
                  {row().label}
                </Text>
                <Text
                  class="select-none text-xs text-muted-foreground"
                  style={{ numberOfLines: 1 }}
                >
                  {row().description}
                </Text>
              </View>
              <Text class="select-none text-xs text-muted-foreground">
                {completionKindLabel(row().tone)}
              </Text>
            </Button>
          );
        }}
      </Each>
    </View>
  );
}
