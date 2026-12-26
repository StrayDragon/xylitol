// ~keep
// 受控输入壳：包裹 nsh/base Input，收口语义色与 safeHandler 异常护栏，防止 Feature Views 直接导入 nsh/base 交互控件。

import type { PasteBehavior, PasteEvent, SubmitBehavior } from "nsh";
import { Input as BaseInput } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface UiInputProps {
  value: string;
  placeholder?: string;
  multiline?: boolean;
  readonly?: boolean;
  autoFocus?: boolean;
  submitBehavior?: SubmitBehavior;
  pasteBehavior?: PasteBehavior;
  pasteMaxSize?: number;
  maxLength?: number;
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  onChange?: (e: { value: string }) => void;
  onSubmit?: (e: { text: string }) => void;
  onPaste?: (e: PasteEvent) => void;
  onBlur?: () => void;
  onError?: HandlerErrorSink;
}

export function Input(props: UiInputProps) {
  const handleChange = safeHandler((e: { value: string }) => {
    props.onChange?.(e);
  }, props.onError);
  const handleSubmit = safeHandler((e: { text: string }) => {
    props.onSubmit?.(e);
  }, props.onError);
  const handlePaste = safeHandler((e: PasteEvent) => {
    props.onPaste?.(e);
  }, props.onError);
  const handleBlur = safeHandler(() => {
    props.onBlur?.();
  }, props.onError);

  return (
    <BaseInput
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
      class={`text-sm text-foreground placeholder:text-muted-foreground focus-visible:outline-2 focus-visible:outline-ring ${props.class ?? ""}`}
      onChange={handleChange}
      onSubmit={handleSubmit}
      onPaste={props.onPaste ? handlePaste : undefined}
      onBlur={props.onBlur ? handleBlur : undefined}
    />
  );
}
