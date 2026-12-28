// ~keep
// 紧凑视图网格浮层出口：包 nsh/base Popover 负责锚定、Esc 关闭与焦点归还；网格项走 Button，左右键由容器捕获切页。
// GUI 翻页箭头为 16x16 语义 SVG（Icon），TUI 使用 ‹ / › Unicode 字符。

import { platform, Text, View, type JSX, type ViewRef } from "nsh";
import { Popover } from "nsh/base";
import { Button } from "./Button";
import { Icon } from "./Icon";
import { safeHandler, type HandlerErrorSink } from "./safe";
import { LAYOUT } from "./tokens";

export interface UiGridViewMenuItem {
  readonly id: string;
  readonly label: string;
  readonly accessibilityLabel: string;
  readonly selected?: boolean;
  readonly disabled?: boolean;
  readonly testID?: string;
  // ~keep 每个视图可带第二动作（在下方分屏）；省略则只显示切换动作。
  readonly splitActionLabel?: string;
  readonly splitAccessibilityLabel?: string;
  readonly splitDisabled?: boolean;
  readonly splitTestID?: string;
}

export interface UiGridViewMenuProps {
  open: boolean;
  trigger: JSX.Element;
  accessibilityLabel: string;
  items: readonly UiGridViewMenuItem[];
  page: number;
  pageCount: number;
  initialPage: number;
  columns: number;
  onPageChange: (page: number) => void;
  onOpenChange: (open: boolean) => void;
  onSelect: (id: string) => void;
  onSplit?: (id: string) => void;
  onClosed?: () => void;
  emptyLabel?: string;
  hint?: string;
  testID?: string;
  prevTestID?: string;
  nextTestID?: string;
  pageTestID?: string;
  onError?: HandlerErrorSink;
}

const TUI_PAGE_PREV = "‹";
const TUI_PAGE_NEXT = "›";

export function GridViewMenu(props: UiGridViewMenuProps) {
  const isTerminal = platform.idiom === "terminal";
  let nodeRef: ViewRef | null = null;

  const handlePage = safeHandler((next: number) => {
    if (next < 0 || next >= props.pageCount) return;
    props.onPageChange(next);
    nodeRef?.focus();
  }, props.onError);
  const handleSelect = safeHandler((id: string) => {
    props.onSelect(id);
    props.onOpenChange(false);
    props.onClosed?.();
  }, props.onError);
  const handleSplit = safeHandler((id: string) => {
    props.onSplit?.(id);
    props.onOpenChange(false);
    props.onClosed?.();
  }, props.onError);
  const handleOpenChange = safeHandler((event: { open: boolean }) => {
    props.onOpenChange(event.open);
    if (!event.open) props.onClosed?.();
  }, props.onError);
  const handleKeyDown = safeHandler((event: { key: string }) => {
    if (event.key === "ArrowLeft") handlePage(props.page - 1);
    else if (event.key === "ArrowRight") handlePage(props.page + 1);
  }, props.onError);
  const handleOpen = safeHandler(() => {
    // ~keep 每次展开回到当前视图所在页；在事件回调里读取，避免 effect 追踪翻页信号后把页面重置回来。
    props.onPageChange(props.initialPage);
    nodeRef?.focus();
  }, props.onError);

  const rows = () => {
    const out: UiGridViewMenuItem[][] = [];
    const columns = Math.max(1, props.columns);
    for (let index = 0; index < props.items.length; index += columns) {
      out.push(props.items.slice(index, index + columns));
    }
    return out;
  };

  const prevGlyph = () => TUI_PAGE_PREV;
  const nextGlyph = () => TUI_PAGE_NEXT;

  return (
    <Popover
      open={props.open}
      placement="bottom"
      align="start"
      offset={4}
      onOpenChange={handleOpenChange}
      onOpen={handleOpen}
      popupClass="rounded-(--radius) bg-popover p-1"
      trigger={props.trigger}
    >
      <View
        testID={props.testID}
        ref={(node: ViewRef) => {
          nodeRef = node;
        }}
        focusable
        captureKeys={["arrowleft", "arrowright"]}
        accessibilityLabel={props.accessibilityLabel}
        class="flex-col gap-1 rounded-(--radius) focus-visible:outline-2 focus-visible:outline-ring"
        style={{ width: isTerminal ? 38 * LAYOUT.cellWidthPt : 320 }}
        onKeyDown={handleKeyDown}
      >
        <If when={Boolean(props.emptyLabel)}>
          {() => (
            <Text class="select-none px-1 py-0.5 text-xs text-muted-foreground">
              {props.emptyLabel ?? ""}
            </Text>
          )}
        </If>
        <Each of={rows()} key={(row) => row.map((item) => item.id).join("|")}>
          {(row) => (
            <View class="flex-row items-stretch gap-1">
              <Each of={row()} key={(item) => item.id}>
                {(item) => (
                  <View class="min-w-0 flex-1 flex-row items-center gap-0.5">
                    <Button
                      testID={item().testID}
                      variant="ghost"
                      size="sm"
                      selected={item().selected === true}
                      disabled={item().disabled === true}
                      class={`min-w-0 flex-1 justify-start px-1.5 ${
                        item().selected === true
                          ? "bg-primary/15 font-semibold text-primary hover:bg-primary/20"
                          : ""
                      }`}
                      accessibilityLabel={item().accessibilityLabel}
                      onPress={() => handleSelect(item().id)}
                    >
                      <Text
                        class={`min-w-0 flex-1 select-none text-xs ${
                          item().selected === true
                            ? "font-semibold text-primary"
                            : "text-foreground"
                        }`}
                        style={{ numberOfLines: 1 }}
                      >
                        {item().label}
                      </Text>
                    </Button>
                    <If when={Boolean(item().splitActionLabel)}>
                      {() => (
                        <Button
                          testID={item().splitTestID}
                          variant="ghost"
                          size="xs"
                          disabled={item().splitDisabled === true}
                          class="shrink-0 px-1"
                          accessibilityLabel={
                            item().splitAccessibilityLabel ??
                            item().splitActionLabel ??
                            "在下方分屏"
                          }
                          onPress={() => handleSplit(item().id)}
                        >
                          <Text
                            class={`select-none text-xs ${
                              item().splitDisabled === true
                                ? "text-muted-foreground"
                                : "text-primary"
                            }`}
                          >
                            {item().splitActionLabel}
                          </Text>
                        </Button>
                      )}
                    </If>
                  </View>
                )}
              </Each>
            </View>
          )}
        </Each>
        <If when={props.pageCount > 1}>
          {() => (
            <View class="flex-row items-center justify-between gap-1">
              <Button
                testID={props.prevTestID}
                variant="ghost"
                size="xs"
                disabled={props.page <= 0}
                accessibilityLabel="上一页"
                onPress={() => handlePage(props.page - 1)}
              >
                <If
                  when={isTerminal}
                  else={<Icon name="moveLeft" tone="primary" size="xs" />}
                >
                  {() => (
                    <Text class="select-none text-xs text-primary">{prevGlyph()}</Text>
                  )}
                </If>
              </Button>
              <Text
                testID={props.pageTestID}
                class="select-none text-xs text-muted-foreground"
              >
                {`${props.page + 1}/${props.pageCount}`}
              </Text>
              <Button
                testID={props.nextTestID}
                variant="ghost"
                size="xs"
                disabled={props.page >= props.pageCount - 1}
                accessibilityLabel="下一页"
                onPress={() => handlePage(props.page + 1)}
              >
                <If
                  when={isTerminal}
                  else={<Icon name="moveRight" tone="primary" size="xs" />}
                >
                  {() => (
                    <Text class="select-none text-xs text-primary">{nextGlyph()}</Text>
                  )}
                </If>
              </Button>
            </View>
          )}
        </If>
        <If when={Boolean(props.hint)}>
          {() => (
            <Text class="select-none px-1 text-xs text-muted-foreground">
              {props.hint ?? ""}
            </Text>
          )}
        </If>
      </View>
    </Popover>
  );
}
