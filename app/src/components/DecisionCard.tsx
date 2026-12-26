// ~keep
// 统一一等 [[DecisionGate]] 卡片（同时承接可写与 Viewer 只读态）：经 src/ui/ FacetSurface 与 Button 组装，零裸 View 按钮。

import { Text, View } from "nsh";
import type { PendingDecisionProjection } from "../protocol";
import { partitionDecisionSummary } from "../selectors";
import { Button, FacetSurface } from "../ui";

export const DECISION_CARD_IDS = {
  card: (token: string) => `decision-card-${token}`,
  title: "decision-title",
  detail: "decision-detail",
  approve: (token: string) => `decision-approve-${token}`,
  deny: (token: string) => `decision-deny-${token}`,
} as const;

export function DecisionCard(props: {
  decision: PendingDecisionProjection;
  readOnly?: boolean;
  onApprove: () => void;
  onDeny: () => void;
}) {
  const partitioned = () => partitionDecisionSummary(props.decision.request_summary);

  return (
    <FacetSurface
      testID={DECISION_CARD_IDS.card(props.decision.decision_token)}
      tone="warning"
      elevation="focus"
    >
      <Text testID={DECISION_CARD_IDS.title} class="select-none text-sm font-semibold text-foreground">
        {`[[DecisionGate]] ${props.decision.request_kind}`}
      </Text>
      <View testID={DECISION_CARD_IDS.detail} class="gap-0.5">
        <Each of={partitioned().highlights} key={(item) => item.key}>
          {(item) => (
            <Text class="select-text text-xs font-semibold text-foreground">
              {`${item().key}: ${item().value}`}
            </Text>
          )}
        </Each>
        <Each of={partitioned().remaining} key={(item) => item.key}>
          {(item) => (
            <Text class="select-text text-xs text-muted-foreground">
              {`${item().key}: ${item().value}`}
            </Text>
          )}
        </Each>
      </View>
      <If
        when={!props.readOnly}
        else={
          <Text class="select-none text-xs text-muted-foreground">
            只读围观：不能批准或拒绝决策
          </Text>
        }
      >
        {() => (
          <View class="flex-row gap-2 pt-1">
            <Button
              testID={DECISION_CARD_IDS.approve(props.decision.decision_token)}
              label="批准"
              variant="primary"
              onPress={props.onApprove}
            />
            <Button
              testID={DECISION_CARD_IDS.deny(props.decision.decision_token)}
              label="拒绝"
              variant="secondary"
              onPress={props.onDeny}
            />
          </View>
        )}
      </If>
    </FacetSurface>
  );
}
