// ~keep
// 通用可折叠行榜样件：展开态完全受控（由外层 Store 按稳定 id 管理），整行悬停微提亮，TUI 用 ▸/▾、Web/GUI 用 16x16 SVG。

import { Text, View, type JSX } from "nsh";
import { Button as BaseButton, Collapsible } from "nsh/base";
import { Icon } from "./Icon";
import type { IconTier } from "./icons";
import { MOTION_CLASSES } from "./motion";
import { safeHandler, type HandlerErrorSink } from "./safe";
import { TONE_CLASSES, type SemanticTone } from "./tokens";

export interface UiCollapsibleRowProps {
  open: boolean;
  title: string;
  meta?: string;
  tone?: SemanticTone;
  iconTier?: IconTier;
  testID?: string;
  triggerTestID?: string;
  accessibilityLabel?: string;
  class?: string;
  onToggle: () => void;
  onError?: HandlerErrorSink;
  children?: JSX.Element;
}

export function CollapsibleRow(props: UiCollapsibleRowProps) {
  const tone = () => TONE_CLASSES[props.tone ?? "neutral"];
  const handleToggle = safeHandler(() => {
    props.onToggle();
  }, props.onError);

  return (
    <Collapsible
      testID={props.testID}
      open={props.open}
      reveal
      class={`gap-1 ${props.class ?? ""}`}
      content={<View class="pl-3">{props.children}</View>}
    >
      <BaseButton
        testID={props.triggerTestID}
        accessibilityLabel={props.accessibilityLabel ?? props.title}
        accessibilityState={{ expanded: props.open }}
        class={`flex-row items-center gap-1.5 rounded-(--radius) px-1.5 py-0.5 focus-visible:outline-2 focus-visible:outline-ring ${MOTION_CLASSES.rowHover}`}
        onPress={handleToggle}
      >
        <Icon
          name={props.open ? "expanded" : "collapsed"}
          tone="neutral"
          size="xs"
          iconTier={props.iconTier}
        />
        <Text class={`select-none text-xs font-semibold ${tone().text}`}>
          {props.title}
        </Text>
        <If when={Boolean(props.meta)}>
          {() => (
            <Text class="select-none text-xs text-muted-foreground">
              {props.meta}
            </Text>
          )}
        </If>
      </BaseButton>
    </Collapsible>
  );
}
