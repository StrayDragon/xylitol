// ~keep
// 受控树形原语薄壳：包裹 nsh/base Tree，强制 flex-1 占满 Dock 高度并统一 safeHandler 异常护栏；
// Web/GUI 默认补齐层级缩进与折叠箭头（nsh 0.11 无 renderItem 时仅终端绘制缩进）。

import { platform, Text, View, type JSX } from "nsh";
import { Tree as BaseTree, type TreeEntry, type TreeItem } from "nsh/base";
import { Icon } from "./Icon";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type { TreeItem };

export const TREE_IDS = {
  item: (id: string) => `tree-item-${id}`,
  icon: (id: string) => `tree-icon-${id}`,
} as const;

export interface UiTreeProps {
  items: readonly TreeItem[];
  selected?: string | null;
  expanded?: readonly string[];
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  listClass?: string;
  itemClass?: string;
  header?: JSX.Element;
  empty?: JSX.Element;
  renderItem?: (entry: TreeEntry) => JSX.Element;
  onSelectedChange?: (id: string) => void;
  onAction?: (id: string) => void;
  onItemPress?: (id: string, clicks: number) => void;
  onExpandedChange?: (ids: string[]) => void;
  onError?: HandlerErrorSink;
}

// ~keep 1A 选中态：整行高亮色带 + 加粗，列表项左侧不叠竖条；终端侧用低饱和 primary/20 避免 reversed+dim 过曝。
const DEFAULT_ITEM_CLASS =
  "rounded-(--radius) px-1.5 py-0.5 text-foreground selected:bg-accent selected:text-accent-foreground selected:font-semibold hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring";
const TERMINAL_ITEM_CLASS =
  "rounded-(--radius) px-1.5 py-0.5 text-foreground selected:bg-primary/20 selected:text-foreground selected:font-semibold hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring";

function defaultWebTreeItem(
  entry: TreeEntry,
  expanded: readonly string[] | undefined,
): JSX.Element {
  return (
    <View
      class="flex-row items-center gap-1"
      style={{ paddingLeft: entry.depth * 14 }}
    >
      <If
        when={entry.folder}
        else={<View style={{ width: 12 }} />}
      >
        {() => (
          <Icon
            testID={TREE_IDS.icon(entry.id)}
            name={expanded?.includes(entry.id) ? "expanded" : "collapsed"}
            tone="neutral"
            size="xs"
          />
        )}
      </If>
      <Text
        testID={TREE_IDS.item(entry.id)}
        class="select-none text-xs text-foreground"
        style={{ numberOfLines: 1 }}
      >
        {entry.label}
      </Text>
    </View>
  );
}

export function TreeView(props: UiTreeProps) {
  const isTerminal = platform.idiom === "terminal";
  const handleSelected = safeHandler((event: { selected: string }) => {
    props.onSelectedChange?.(event.selected);
  }, props.onError);
  const handleAction = safeHandler((event: { id: string }) => {
    props.onAction?.(event.id);
  }, props.onError);
  const handleItemPress = safeHandler((event: { id: string; clicks: number }) => {
    props.onItemPress?.(event.id, event.clicks);
  }, props.onError);
  const handleExpanded = safeHandler((event: { expanded: string[] }) => {
    props.onExpandedChange?.(event.expanded);
  }, props.onError);

  return (
    <BaseTree
      testID={props.testID}
      accessibilityLabel={props.accessibilityLabel}
      items={props.items as TreeItem[]}
      selected={props.selected ?? null}
      expanded={props.expanded ? [...props.expanded] : null}
      class={`flex-1 text-foreground ${props.class ?? ""}`}
      listClass={props.listClass ?? "gap-0.5"}
      itemClass={
        props.itemClass ?? (isTerminal ? TERMINAL_ITEM_CLASS : DEFAULT_ITEM_CLASS)
      }
      header={props.header}
      empty={props.empty}
      renderItem={
        props.renderItem ??
        (isTerminal
          ? undefined
          : (entry: TreeEntry) => defaultWebTreeItem(entry, props.expanded))
      }
      onSelectedChange={props.onSelectedChange ? handleSelected : undefined}
      onAction={props.onAction ? handleAction : undefined}
      onItemPress={props.onItemPress ? handleItemPress : undefined}
      onExpandedChange={props.onExpandedChange ? handleExpanded : undefined}
    />
  );
}
