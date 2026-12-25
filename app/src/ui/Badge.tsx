// ~keep
// 无复古方括号的语义徽章：直接消费 6 语义色相带 Token，适配 TUI 与 Web。

import { Text, View } from "nsh";
import { TONE_CLASSES, type SemanticTone } from "./tokens";

export interface UiBadgeProps {
  label: string;
  tone?: SemanticTone;
  subtle?: boolean;
  testID?: string;
  class?: string;
}

export function Badge(props: UiBadgeProps) {
  const tone = () => TONE_CLASSES[props.tone ?? "neutral"];
  return (
    <View
      testID={props.testID}
      class={`rounded-(--radius) px-1.5 ${props.subtle ? "bg-muted" : tone().badgeBg} ${props.class ?? ""}`}
    >
      <Text class={`text-xs font-semibold ${props.subtle ? tone().text : tone().badgeText}`}>
        {props.label}
      </Text>
    </View>
  );
}
