// ~keep
// 受控可选列表：统一整行高亮色带 + 加粗选中态，并接管 ↑/↓ 键盘移动与 Enter 激活前的选中同步，供弹层复用。

import { effect, keymap, Text, View, type JSX } from "nsh";
import { Button } from "./Button";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface SelectableListItemState {
  index: number;
  selected: boolean;
}

export interface UiSelectableListProps<T> {
  items: () => readonly T[];
  keyOf: (item: T) => string;
  selectedIndex: () => number;
  onSelectedIndexChange: (index: number) => void;
  onActivate: (item: T, index: number) => void;
  renderItem: (item: T, state: SelectableListItemState) => JSX.Element;
  itemTestID: (item: T) => string | undefined;
  itemAccessibilityLabel: (item: T) => string;
  testID?: string;
  class?: string;
  empty?: JSX.Element;
  onError?: HandlerErrorSink;
  // ~keep 传入搜索框聚焦状态时仅在聚焦期间接管上下键，避免与弹层内其它控件原生方向键冲突。
  keyboardActive?: () => boolean;
}

export function SelectableList<T>(props: UiSelectableListProps<T>) {
  // ~keep 聚焦搜索框期间以 forFocus 接管上下键，TUI 才不会被输入框原生方向键吞掉。
  effect(() => {
    if (props.keyboardActive && !props.keyboardActive()) return;
    const moveBy = (delta: number) => {
      const rows = props.items();
      if (rows.length === 0) return;
      const current = Math.min(Math.max(props.selectedIndex(), 0), rows.length - 1);
      props.onSelectedIndexChange((current + delta + rows.length) % rows.length);
    };
    const up = keymap.bind(
      "up",
      safeHandler(() => moveBy(-1), props.onError),
      { when: "always", forFocus: true, repeat: true },
    );
    const down = keymap.bind(
      "down",
      safeHandler(() => moveBy(1), props.onError),
      { when: "always", forFocus: true, repeat: true },
    );
    return () => {
      up();
      down();
    };
  });

  return (
    <View testID={props.testID} class={props.class ?? "gap-0.5"}>
      <If when={props.items().length === 0}>
        {() =>
          props.empty ?? (
            <Text class="select-none text-xs text-muted-foreground">暂无匹配项</Text>
          )
        }
      </If>
      <Each of={props.items()} key={(item) => props.keyOf(item)}>
        {(item, localIndex) => {
          const index = () => localIndex();
          const selected = () => props.selectedIndex() === index();
          return (
            <Button
              testID={props.itemTestID(item())}
              variant="ghost"
              size="sm"
              selected={selected()}
              class={`w-full flex-row items-center justify-between gap-2 rounded-(--radius) px-2 py-1 ${
                selected() ? "bg-accent font-semibold" : ""
              }`}
              accessibilityLabel={props.itemAccessibilityLabel(item())}
              onPress={() => {
                props.onSelectedIndexChange(index());
                props.onActivate(item(), index());
              }}
            >
              {props.renderItem(item(), { index: index(), selected: selected() })}
            </Button>
          );
        }}
      </Each>
    </View>
  );
}
