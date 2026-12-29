// ~keep
// 榜样组件：无框 Surface 色带 + 左侧语义竖条（TUI 用无填色外框 border-l-2 贯通多行，Web/GUI 同节点 border-l-2），彻底取代四面闭合方框。

import { platform, View, type JSX, type StyleProp, type ViewStyle } from "nsh";
import type { IconTier } from "./icons";
import { TONE_CLASSES, type SemanticTone } from "./tokens";

export type FacetElevation = "focus" | "well";

export interface FacetSurfaceProps {
  tone?: SemanticTone;
  elevation?: FacetElevation;
  iconTier?: IconTier;
  padded?: boolean;
  gap?: "compact" | "roomy";
  testID?: string;
  class?: string;
  style?: StyleProp<ViewStyle>;
  children?: JSX.Element;
}

export function FacetSurface(props: FacetSurfaceProps) {
  const tone = () => TONE_CLASSES[props.tone ?? "primary"];
  const surfaceBg = () => (props.elevation === "well" ? "bg-surface-code" : "bg-card");
  const gapClass = () => (props.gap === "roomy" ? "gap-1.5" : "gap-1");
  const isTerminal = platform.idiom === "terminal";

  if (isTerminal) {
    return (
      <View
        testID={props.testID}
        class={`flex-col ${tone().stripeBorder} ${props.class ?? ""}`}
        style={props.style}
      >
        {/* ~keep TUI 同一节点禁止混写填色与边框；无填色外框承担全高左竖条，内层单独填充 Surface。 */}
        <View class={`flex-1 ${gapClass()} ${surfaceBg()} ${props.padded === false ? "" : "px-1"}`}>
          {props.children}
        </View>
      </View>
    );
  }

  return (
    <View
      testID={props.testID}
      class={`${gapClass()} rounded-r-(--radius) ${props.padded === false ? "" : "px-3 py-2"} ${surfaceBg()} ${tone().stripeBorder} ${props.class ?? ""}`}
      style={props.style}
    >
      {props.children}
    </View>
  );
}
