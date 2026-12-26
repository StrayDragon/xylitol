// ~keep
// 受控单选原语薄壳：包裹 nsh/base RadioGroup/Radio，收口 safeHandler 异常护栏与跨端指示点（TUI 由原生绘制）。

import { platform, Text, View, type JSX } from "nsh";
import { Radio as BaseRadio, RadioGroup as BaseRadioGroup } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface UiRadioGroupProps {
  axis?: "vertical" | "horizontal";
  invalid?: boolean;
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  children?: JSX.Element;
}

export function RadioGroup(props: UiRadioGroupProps) {
  return (
    <BaseRadioGroup
      testID={props.testID}
      axis={props.axis ?? "vertical"}
      invalid={props.invalid}
      accessibilityLabel={props.accessibilityLabel}
      class={`${props.axis === "horizontal" ? "flex-row flex-wrap gap-2" : "flex-col gap-1"} ${props.class ?? ""}`}
    >
      {props.children}
    </BaseRadioGroup>
  );
}

export interface UiRadioProps {
  checked?: boolean;
  disabled?: boolean;
  invalid?: boolean;
  testID?: string;
  label?: string;
  accessibilityLabel?: string;
  class?: string;
  children?: JSX.Element;
  onCheckedChange?: (checked: boolean) => void;
  onError?: HandlerErrorSink;
}

export function Radio(props: UiRadioProps) {
  const handleChange = safeHandler((event: { checked: boolean }) => {
    props.onCheckedChange?.(event.checked);
  }, props.onError);
  const isTerminal = platform.idiom === "terminal";

  return (
    <BaseRadio
      testID={props.testID}
      checked={props.checked}
      disabled={props.disabled}
      invalid={props.invalid}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      class={`flex-row items-center gap-1 rounded-(--radius) px-1 py-0.5 focus-visible:outline-2 focus-visible:outline-ring ${props.class ?? ""}`}
      onChange={handleChange}
    >
      <If when={!isTerminal}>
        {() => (
          <View
            class={
              props.checked
                ? "h-2.5 w-2.5 rounded-full border-2 border-primary bg-primary"
                : "h-2.5 w-2.5 rounded-full border border-border"
            }
          />
        )}
      </If>
      <If when={Boolean(props.children)} else={
        <Text class="select-none text-xs text-foreground">{props.label}</Text>
      }>
        {() => props.children}
      </If>
    </BaseRadio>
  );
}
