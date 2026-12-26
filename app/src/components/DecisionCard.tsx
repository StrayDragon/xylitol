// ~keep
// 通用结构化审批卡片：经 partitionDecisionSummary 消费任意请求字段，展示过期倒计时与未来沙箱 grant 扩展槽。

import { effect, signal, Text, View } from "nsh";
import type { PendingDecisionProjection } from "../protocol";
import { partitionDecisionSummary } from "../selectors";
import { Button, FacetSurface } from "../ui";

export const DECISION_CARD_IDS = {
  card: (token: string) => `decision-card-${token}`,
  title: "decision-title",
  detail: "decision-detail",
  highlight: (token: string, key: string) => `decision-highlight-${token}-${key}`,
  remaining: (token: string, key: string) => `decision-remaining-${token}-${key}`,
  countdown: (token: string) => `decision-countdown-${token}`,
  readonly: (token: string) => `decision-readonly-${token}`,
  grantSlot: (token: string) => `decision-grant-slot-${token}`,
  approve: (token: string) => `decision-approve-${token}`,
  deny: (token: string) => `decision-deny-${token}`,
} as const;

function grantText(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

function formatCountdown(remainingMs: number): string {
  if (remainingMs <= 0) return "已过期";
  const totalSeconds = Math.ceil(remainingMs / 1000);
  if (totalSeconds > 24 * 3600) return "剩余 >24h";
  if (totalSeconds >= 3600) {
    const hours = Math.floor(totalSeconds / 3600);
    const minutes = Math.floor((totalSeconds % 3600) / 60);
    return `剩余 ${hours}h${minutes}m`;
  }
  if (totalSeconds >= 60) {
    const minutes = Math.floor(totalSeconds / 60);
    const seconds = totalSeconds % 60;
    return `剩余 ${minutes}m${seconds}s`;
  }
  return `剩余 ${totalSeconds}s`;
}

export function DecisionCard(props: {
  decision: PendingDecisionProjection;
  readOnly?: boolean;
  onApprove: () => void;
  onDeny: () => void;
  grant?: unknown;
}) {
  const partitioned = () => partitionDecisionSummary(props.decision.request_summary);
  const now = signal(Date.now());

  // ~keep 倒计时按秒推进，过期后停在“已过期”；由到期时间驱动，避免空跑无意义定时器。
  effect(() => {
    const current = now();
    const remaining = props.decision.expires_at_ms - current;
    if (remaining <= 0) return;
    const delay = Math.min(remaining, 1000);
    const handle = setTimeout(() => {
      now.set(Date.now());
    }, delay + 5);
    return () => clearTimeout(handle);
  });

  const remainingMs = () => Math.max(0, props.decision.expires_at_ms - now());
  const expired = () => remainingMs() <= 0;

  return (
    <FacetSurface
      testID={DECISION_CARD_IDS.card(props.decision.decision_token)}
      tone="warning"
      elevation="focus"
    >
      <View class="flex-row items-center justify-between gap-2">
        <Text
          testID={DECISION_CARD_IDS.title}
          class="select-none text-sm font-semibold text-foreground"
        >
          {`审批请求 · ${props.decision.request_kind}`}
        </Text>
        <Text
          testID={DECISION_CARD_IDS.countdown(props.decision.decision_token)}
          class={expired() ? "select-none text-xs text-destructive" : "select-none text-xs text-warning"}
        >
          {formatCountdown(remainingMs())}
        </Text>
      </View>
      <View testID={DECISION_CARD_IDS.detail} class="gap-0.5">
        <Each of={partitioned().highlights} key={(item) => item.key}>
          {(item) => (
            <Text
              testID={DECISION_CARD_IDS.highlight(
                props.decision.decision_token,
                item().key,
              )}
              class={
                item().key === "risk_level"
                  ? "select-text text-xs font-semibold text-warning"
                  : "select-text text-xs font-semibold text-foreground"
              }
            >
              {`${item().key}: ${item().value}`}
            </Text>
          )}
        </Each>
        <Each of={partitioned().remaining} key={(item) => item.key}>
          {(item) => (
            <Text
              testID={DECISION_CARD_IDS.remaining(
                props.decision.decision_token,
                item().key,
              )}
              class="select-text text-xs text-muted-foreground"
            >
              {`${item().key}: ${item().value}`}
            </Text>
          )}
        </Each>
      </View>
      <If when={props.grant !== undefined && props.grant !== null}>
        {() => (
          <View
            testID={DECISION_CARD_IDS.grantSlot(props.decision.decision_token)}
            class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1"
          >
            <Text class="text-xs text-muted-foreground">沙箱授权扩展</Text>
            <Text class="select-text text-xs text-foreground">
              {grantText(props.grant)}
            </Text>
          </View>
        )}
      </If>
      <If
        when={!props.readOnly}
        else={
          <Text
            testID={DECISION_CARD_IDS.readonly(props.decision.decision_token)}
            class="select-none text-xs text-muted-foreground"
          >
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
