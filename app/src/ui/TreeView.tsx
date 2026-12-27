// ~keep
// 受控树形原语薄壳：包裹 nsh/base Tree，强制 flex-1 占满 Dock 高度并统一 safeHandler 异常护栏；feature views 经此出口消费。

import type { JSX } from "nsh";
import { Tree as BaseTree, type TreeEntry, type TreeItem } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type { TreeItem };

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

// ~keep 1A 选中态：整行高亮色带 + 加粗，列表项左侧不叠竖条（竖条仅留给 FacetSurface）。
const DEFAULT_ITEM_CLASS =
  "rounded-(--radius) px-1.5 py-0.5 text-foreground selected:bg-accent selected:text-accent-foreground selected:font-semibold hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring";

export function TreeView(props: UiTreeProps) {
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
      itemClass={props.itemClass ?? DEFAULT_ITEM_CLASS}
      header={props.header}
      empty={props.empty}
      renderItem={props.renderItem}
      onSelectedChange={props.onSelectedChange ? handleSelected : undefined}
      onAction={props.onAction ? handleAction : undefined}
      onItemPress={props.onItemPress ? handleItemPress : undefined}
      onExpandedChange={props.onExpandedChange ? handleExpanded : undefined}
    />
  );
}
