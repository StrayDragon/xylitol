// ~keep
// 受控复选框封装：包裹 nsh/base Checkbox，收口 safeHandler 异常护栏，防止 Feature Views 直接导入交互控件。

import type { JSX } from "nsh";
import { Checkbox as BaseCheckbox } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export interface UiCheckboxProps {
  checked?: boolean;
  disabled?: boolean;
  testID?: string;
  accessibilityLabel?: string;
  class?: string;
  onCheckedChange?: (checked: boolean) => void;
  onError?: HandlerErrorSink;
  children?: JSX.Element;
}

export function Checkbox(props: UiCheckboxProps) {
  const handleChange = safeHandler((event: { checked: boolean }) => {
    props.onCheckedChange?.(event.checked);
  }, props.onError);

  return (
    <BaseCheckbox
      testID={props.testID}
      checked={props.checked}
      disabled={props.disabled}
      accessibilityLabel={props.accessibilityLabel}
      indicatorClass="h-4 w-4 shrink-0 rounded-sm border border-border bg-surface-code checked:border-primary checked:bg-primary"
      class={`flex-row items-center gap-2 rounded-(--radius) px-0.5 py-0.5 focus-visible:outline-2 focus-visible:outline-ring ${props.class ?? ""}`}
      onChange={handleChange}
    >
      {props.children}
    </BaseCheckbox>
  );
}
