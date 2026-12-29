// ~keep
// 受控外链原语薄壳：包裹 nsh/base Link（TUI 走 OSC 8 原生超链），统一 safeHandler 异常护栏。

import type { JSX } from "nsh";
import { Link as BaseLink } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface UiLinkProps {
  href: string;
  title?: string;
  disabled?: boolean;
  testID?: string;
  accessibilityLabel?: string;
  accessibilityHint?: string;
  class?: string;
  children?: JSX.Element;
  onPress?: () => void;
  onOpen?: (href: string) => void;
  onError?: HandlerErrorSink;
}

export function Link(props: UiLinkProps) {
  const handleOpen = safeHandler((event: { href: string }) => {
    props.onOpen?.(event.href);
  }, props.onError);
  const handlePress = safeHandler(() => {
    if (props.disabled) return;
    props.onPress?.();
  }, props.onError);

  return (
    <BaseLink
      testID={props.testID}
      href={props.href}
      title={props.title}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      accessibilityHint={props.accessibilityHint}
      class={`cursor-pointer text-xs text-primary underline ${props.class ?? ""}`}
      onOpen={props.onOpen ? handleOpen : undefined}
      onPress={props.onPress ? handlePress : undefined}
    >
      {props.children}
    </BaseLink>
  );
}
