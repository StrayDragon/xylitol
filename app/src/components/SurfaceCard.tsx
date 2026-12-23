// ~keep
// 极薄不透明 SurfacePayload 扩展槽（namespace = "ui.surface"）：未知 kind 确定性渲染 fallback_text。

import { Text, View } from "nsh";
import type { SurfacePayload } from "../protocol";

export function SurfaceCard(props: { payload: SurfacePayload }) {
  return (
    <View
      testID={`surface-card-${props.payload.surface_id}`}
      class="gap-1 rounded-md border border-border px-3 py-2"
    >
      <Text testID="surface-title" class="text-sm font-semibold text-foreground">
        {props.payload.title ?? props.payload.kind}
      </Text>
      <Text testID="surface-fallback" class="text-xs text-muted-foreground">
        {props.payload.fallback_text || props.payload.state_text}
      </Text>
    </View>
  );
}
