// ~keep
// 对话流统一视觉容器：常规步骤使用低对比 Surface 色带（surface 选 muted/code）；高关注容器经 striped+tone 由 FacetSurface 叠加 2px 语义竖条（TUI 填色与边框分节点）；bare 供外层已着色的嵌套行仅保留结构与无障碍 id。

import { platform, View, type JSX } from "nsh";
import { FacetSurface, type SemanticTone } from "../../ui";

export interface StreamBandProps {
  striped?: boolean;
  tone?: SemanticTone;
  surface?: "muted" | "code" | "variant";
  padded?: boolean;
  bare?: boolean;
  testID?: string;
  class?: string;
  children?: JSX.Element;
}

export function StreamBand(props: StreamBandProps) {
  if (props.striped) {
    return (
      <FacetSurface
        testID={props.testID}
        tone={props.tone ?? "neutral"}
        elevation={props.surface === "variant" ? "focus" : "well"}
        padded={props.padded}
        gap="roomy"
        class={props.class}
      >
        {props.children}
      </FacetSurface>
    );
  }

  if (props.bare) {
    return (
      <View testID={props.testID} class={`gap-1.5 ${props.class ?? ""}`}>
        {props.children}
      </View>
    );
  }

  const base =
    props.surface === "code"
      ? "bg-surface-code"
      : props.surface === "variant"
        ? "bg-card"
        : "bg-muted";
  // ~keep TUI 单格网格下竖直内边距取整为 0，仅保留水平内边距；圆角仅 Web/GUI 生效。
  const box =
    platform.idiom === "terminal"
      ? `gap-1.5 ${base} ${props.padded === false ? "" : "px-1"}`
      : `gap-1.5 rounded-(--radius) ${base} ${props.padded === false ? "" : "px-3 py-2"}`;
  return (
    <View testID={props.testID} class={`${box} ${props.class ?? ""}`}>
      {props.children}
    </View>
  );
}
