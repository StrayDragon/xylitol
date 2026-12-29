// ~keep
// 受控输入壳：包裹 nsh/base Input，收口语义色与 safeHandler 异常护栏，并支持选区追踪与浮层关闭后的焦点归还。

import { effect, platform, type InputRef, signal } from "nsh";
import type { PasteBehavior, PasteEvent, SubmitBehavior } from "nsh";
import { Input as BaseInput } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface UiInputProps {
  value: string;
  placeholder?: string;
  multiline?: boolean;
  readonly?: boolean;
  borderless?: boolean;
  placeholderClass?: string;
  autoFocus?: boolean;
  submitBehavior?: SubmitBehavior;
  pasteBehavior?: PasteBehavior;
  pasteMaxSize?: number;
  maxLength?: number;
  selectedRange?: { start: number; end?: number };
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  focusRequest?: () => number;
  onChange?: (e: { value: string }) => void;
  onSubmit?: (e: { text: string }) => void;
  onPaste?: (e: PasteEvent) => void;
  onSelectionChange?: (e: { start: number; end: number }) => void;
  onKeyPress?: (e: { key: string }) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  onError?: HandlerErrorSink;
}

export function Input(props: UiInputProps) {
  const inputRef = signal<InputRef | null>(null);
  const handleChange = safeHandler((e: { value: string }) => {
    props.onChange?.(e);
  }, props.onError);
  const handleSubmit = safeHandler((e: { text: string }) => {
    props.onSubmit?.(e);
  }, props.onError);
  const handlePaste = safeHandler((e: PasteEvent) => {
    props.onPaste?.(e);
  }, props.onError);
  const handleSelection = safeHandler((e: { start: number; end: number }) => {
    props.onSelectionChange?.(e);
  }, props.onError);
  const handleKeyPress = safeHandler((e: { key: string }) => {
    props.onKeyPress?.(e);
  }, props.onError);
  const handleBlur = safeHandler(() => {
    props.onBlur?.();
  }, props.onError);
  const handleFocus = safeHandler(() => {
    props.onFocus?.();
  }, props.onError);

  // ~keep 浮层关闭后由 store 递增请求序号，输入器以此归还焦点。
  const focusRequest = props.focusRequest;
  if (focusRequest) {
    effect(() => {
      if (focusRequest() > 0) inputRef()?.focus();
    });
  }

  return (
    <BaseInput
      ref={(ref: InputRef) => inputRef.set(ref)}
      testID={props.testID}
      accessibilityLabel={props.accessibilityLabel}
      value={props.value}
      placeholder={props.placeholder}
      multiline={props.multiline}
      readonly={props.readonly}
      autoFocus={props.autoFocus}
      submitBehavior={props.submitBehavior}
      pasteBehavior={props.pasteBehavior}
      pasteMaxSize={props.pasteMaxSize}
      maxLength={props.maxLength}
      selectedRange={props.selectedRange}
      class={`text-sm text-foreground ${
        props.placeholderClass ?? "placeholder:text-muted-foreground"
      } ${
        props.borderless
          ? "border-0 bg-transparent shadow-none focus-visible:outline-none focus-visible:ring-0"
          : platform.idiom === "terminal"
            ? "focus-visible:outline-none"
            : "rounded-(--radius) border border-border bg-surface-code px-2 py-1 focus-visible:outline-2 focus-visible:outline-ring"
      } ${props.class ?? ""}`}
      onChange={handleChange}
      onSubmit={handleSubmit}
      onPaste={props.onPaste ? handlePaste : undefined}
      onSelectionChange={props.onSelectionChange ? handleSelection : undefined}
      onKeyPress={props.onKeyPress ? handleKeyPress : undefined}
      onFocus={props.onFocus ? handleFocus : undefined}
      onBlur={props.onBlur ? handleBlur : undefined}
    />
  );
}
