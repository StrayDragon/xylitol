// ~keep
// 语义按钮封装：基于 nsh/base Button 构建，禁止用裸 View role="button" 手搓，并默认套入 safeHandler 防止回调异常崩终端。

import { Text } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md";

const VARIANT_CONTAINER: Readonly<Record<ButtonVariant, string>> = Object.freeze({
  primary: "bg-primary active:opacity-80 disabled:opacity-50",
  secondary: "bg-secondary active:opacity-80 disabled:opacity-50",
  ghost: "bg-transparent hover:bg-accent active:opacity-75 disabled:opacity-50",
  danger: "bg-destructive active:opacity-80 disabled:opacity-50",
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
  label: string;
  variant?: ButtonVariant;
  size?: ButtonSize;
  disabled?: boolean;
  selected?: boolean;
  busy?: boolean;
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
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
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      class={`rounded-(--radius) focus-visible:outline-2 focus-visible:outline-ring ${VARIANT_CONTAINER[variant()]} ${SIZE_CLASSES[size()]} ${props.class ?? ""}`}
      onPress={handlePress}
    >
      <Text class={VARIANT_TEXT[variant()]}>{props.label}</Text>
    </BaseButton>
  );
}
