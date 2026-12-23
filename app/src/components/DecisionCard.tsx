// ~keep
// 一等 [[DecisionGate]] 交互卡片：直接消费 PendingDecisionProjection，收到 Fact::DecisionResolved 自动消隐。

import { Text, View } from "nsh";
import type { PendingDecisionProjection } from "../protocol";

function summarizeRequest(summary: Record<string, unknown>): string {
  const tool = typeof summary.tool === "string" ? summary.tool : "";
  const detail = typeof summary.detail === "string" ? summary.detail : "";
  if (tool && detail) return `${tool} · ${detail}`;
  if (tool) return tool;
  return JSON.stringify(summary);
}

export function DecisionCard(props: {
  decision: PendingDecisionProjection;
  onApprove: () => void;
  onDeny: () => void;
}) {
  return (
    <View
      testID={`decision-card-${props.decision.decision_token}`}
      class="gap-2 rounded-md border border-border px-3 py-2"
    >
      <Text testID="decision-title" class="text-sm font-semibold text-foreground">
        {`[[DecisionGate]] ${props.decision.request_kind}`}
      </Text>
      <Text testID="decision-detail" class="text-xs text-muted-foreground">
        {summarizeRequest(props.decision.request_summary)}
      </Text>
      <View class="flex-row gap-2">
        <View
          testID={`decision-approve-${props.decision.decision_token}`}
          role="button"
          accessibilityLabel="批准"
          class="rounded bg-primary px-2 py-1 active:opacity-70"
          onPress={props.onApprove}
        >
          <Text class="text-sm text-primary-foreground">批准</Text>
        </View>
        <View
          testID={`decision-deny-${props.decision.decision_token}`}
          role="button"
          accessibilityLabel="拒绝"
          class="rounded border border-border px-2 py-1 active:opacity-70"
          onPress={props.onDeny}
        >
          <Text class="text-sm text-foreground">拒绝</Text>
        </View>
      </View>
    </View>
  );
}
