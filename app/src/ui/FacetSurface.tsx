// ~keep
// 榜样组件：无框 Surface 色带 + 左侧语义竖条（TUI 用单列 ▎，Web/GUI 用 border-l-2），彻底取代四面闭合方框。

import { platform, Text, View, type JSX } from "nsh";
import { icon, type IconTier } from "./icons";
import { TONE_CLASSES, type SemanticTone } from "./tokens";

export type FacetElevation = "focus" | "well";

export interface FacetSurfaceProps {
  tone?: SemanticTone;
  elevation?: FacetElevation;
  iconTier?: IconTier;
  testID?: string;
  class?: string;
  children?: JSX.Element;
}

export function FacetSurface(props: FacetSurfaceProps) {
  const tone = () => TONE_CLASSES[props.tone ?? "primary"];
  const surfaceBg = () => (props.elevation === "well" ? "bg-surface-code" : "bg-card");
  const isTerminal = platform.idiom === "terminal";

  if (isTerminal) {
    return (
      <View
        testID={props.testID}
        class={`flex-row items-stretch ${surfaceBg()} px-1 ${props.class ?? ""}`}
      >
        <Text class={`pr-1 ${tone().stripeText}`}>{icon("stripe", props.iconTier)}</Text>
        <View class="flex-1 gap-1">{props.children}</View>
      </View>
    );
  }

  return (
    <View
      testID={props.testID}
      class={`gap-1 rounded-(--radius) px-3 py-2 ${surfaceBg()} ${tone().stripeBorder} ${props.class ?? ""}`}
    >
      {props.children}
    </View>
  );
}
