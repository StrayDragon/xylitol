// ~keep
// 语义按钮封装：基于 nsh/base Button 构建，集成动效 Token、focus-visible 与 safeHandler 异常护栏。

import { Text, type JSX } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { MOTION_CLASSES } from "./motion";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md";

const VARIANT_CONTAINER: Readonly<Record<ButtonVariant, string>> = Object.freeze({
  primary: "bg-primary hover:opacity-90 active:opacity-80 disabled:opacity-50",
  secondary: "bg-secondary hover:bg-accent active:opacity-80 disabled:opacity-50",
  ghost: "bg-transparent hover:bg-accent active:opacity-75 disabled:opacity-50",
  danger: "bg-destructive hover:opacity-90 active:opacity-80 disabled:opacity-50",
});

const VARIANT_TEXT: Readonly<Record<ButtonVariant, string>> = Object.freeze({
  primary: "text-primary-foreground font-semibold",
  secondary: "text-secondary-foreground",
  ghost: "text-foreground",
  danger: "text-destructive-foreground font-semibold",
});

const SIZE_CLASSES: Readonly<Record<ButtonSize, string>> = Object.freeze({
  sm: "px-2 py-0.5 text-xs",
  md: "px-3 py-1 text-sm",
});

export interface UiButtonProps {
  label?: string;
  variant?: ButtonVariant;
  size?: ButtonSize;
  disabled?: boolean;
  selected?: boolean;
  busy?: boolean;
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  children?: JSX.Element;
  onPress?: () => void;
  onError?: HandlerErrorSink;
}

export function Button(props: UiButtonProps) {
  const variant = () => props.variant ?? "secondary";
  const size = () => props.size ?? "sm";
  const handlePress = safeHandler(() => {
    if (props.disabled) return;
    props.onPress?.();
  }, props.onError);

  return (
    <BaseButton
      testID={props.testID}
      disabled={props.disabled}
      selected={props.selected}
      busy={props.busy}
      accessibilityLabel={props.accessibilityLabel ?? props.label ?? "按钮"}
      class={`rounded-(--radius) focus-visible:outline-2 focus-visible:outline-ring ${MOTION_CLASSES.buttonPress} ${VARIANT_CONTAINER[variant()]} ${SIZE_CLASSES[size()]} ${props.class ?? ""}`}
      onPress={handlePress}
    >
      <If when={Boolean(props.children)} else={
        <Text class={`select-none ${VARIANT_TEXT[variant()]}`}>
          {props.label}
        </Text>
      }>
        {() => props.children}
      </If>
    </BaseButton>
  );
}
