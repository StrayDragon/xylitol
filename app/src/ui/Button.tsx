// ~keep
// 语义按钮封装：基于 nsh/base Button 构建，集成动效 Token、focus-visible 与 safeHandler 异常护栏。

import { platform, Text, type JSX, type ViewRef } from "nsh";
import { Button as BaseButton } from "nsh/base";
import { MOTION_CLASSES } from "./motion";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "xs" | "sm" | "md";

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

// ~keep nsh-platform-tui 的 stands_out() 会把饱和填充按钮的文字染成同一强调色（蓝底蓝字）；TUI 改用低饱和语义色带 + 高对比前景/语义色文字。
const TERMINAL_VARIANT_CONTAINER: Readonly<Record<ButtonVariant, string>> = Object.freeze({
  primary: "bg-primary/20 hover:bg-primary/30 active:opacity-80 disabled:opacity-50",
  secondary: "bg-secondary hover:bg-accent active:opacity-80 disabled:opacity-50",
  ghost: "bg-transparent hover:bg-accent active:opacity-75 disabled:opacity-50",
  danger: "bg-destructive/20 hover:bg-destructive/30 active:opacity-80 disabled:opacity-50",
});

const TERMINAL_VARIANT_TEXT: Readonly<Record<ButtonVariant, string>> = Object.freeze({
  primary: "text-foreground font-semibold",
  secondary: "text-secondary-foreground",
  ghost: "text-foreground",
  danger: "text-destructive font-semibold",
});

const SIZE_CLASSES: Readonly<Record<ButtonSize, string>> = Object.freeze({
  xs: "px-0.5 py-0 text-xs",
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
  ref?: ViewRef | ((ref: ViewRef) => void);
  onPress?: () => void;
  onError?: HandlerErrorSink;
}

export function Button(props: UiButtonProps) {
  const variant = () => props.variant ?? "secondary";
  const size = () => props.size ?? "sm";
  const isTerminal = platform.idiom === "terminal";
  const containerClass = () =>
    isTerminal ? TERMINAL_VARIANT_CONTAINER[variant()] : VARIANT_CONTAINER[variant()];
  const textClass = () =>
    isTerminal ? TERMINAL_VARIANT_TEXT[variant()] : VARIANT_TEXT[variant()];
  const handlePress = safeHandler(() => {
    if (props.disabled) return;
    props.onPress?.();
  }, props.onError);

  const selectedClass = "selected:bg-accent selected:font-semibold";
  return (
    <BaseButton
      ref={props.ref}
      testID={props.testID}
      disabled={props.disabled}
      selected={props.selected}
      busy={props.busy}
      accessibilityLabel={props.accessibilityLabel ?? props.label ?? "按钮"}
      class={`rounded-(--radius) focus-visible:outline-2 focus-visible:outline-ring ${MOTION_CLASSES.buttonPress} ${containerClass()} ${selectedClass} ${SIZE_CLASSES[size()]} ${props.class ?? ""}`}
      onPress={handlePress}
    >
      <If when={Boolean(props.children)} else={
        <Text class={`select-none ${textClass()}`}>
          {props.label}
        </Text>
      }>
        {() => props.children}
      </If>
    </BaseButton>
  );
}
