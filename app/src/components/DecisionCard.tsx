// ~keep
// 通用结构化审批卡片：经 partitionDecisionSummary 消费任意请求字段，展示过期倒计时与未来沙箱 grant 扩展槽。

import { effect, signal, Text, View } from "nsh";
import type { PendingDecisionProjection, RecoveryResolution } from "../protocol";
import { partitionDecisionSummary } from "../selectors";
import { Button, FacetSurface, Input } from "../ui";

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
  recovery: (token: string, action: RecoveryResolution["action"]) =>
    `decision-recovery-${token}-${action}`,
  recoverySummary: (token: string) => `decision-recovery-summary-${token}`,
} as const;

type RecoveryAction = RecoveryResolution["action"];

const RECOVERY_OPTIONS: readonly RecoveryAction[] = Object.freeze([
  "mark_completed",
  "mark_aborted",
  "replan_after_verify",
]);

const RECOVERY_COPY: Record<
  RecoveryAction,
  { label: string; description: string }
> = Object.freeze({
  mark_completed: {
    label: "标记已完成",
    description:
      "仅在确认工具实际已生效时选择：补记为成功结果，避免把未执行误当成已完成。",
  },
  mark_aborted: {
    label: "标记已中止",
    description:
      "工具未完成或无法确认结果时选择：明确记为中止，防止模型沿用不确定输出。",
  },
  replan_after_verify: {
    label: "验证后重规划",
    description: "先核对现场，再让模型基于验证结果重新规划下一步。",
  },
});

function recoveryActionsFor(summary: Record<string, unknown>): RecoveryAction[] {
  const raw = summary.options;
  if (!Array.isArray(raw)) return [...RECOVERY_OPTIONS];
  const chosen = raw.filter(
    (item): item is RecoveryAction =>
      typeof item === "string" &&
      (RECOVERY_OPTIONS as readonly string[]).includes(item),
  );
  const unique = chosen.filter((item, index) => chosen.indexOf(item) === index);
  return unique.length > 0 ? unique : [...RECOVERY_OPTIONS];
}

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
  onRecovery?: (resolution: RecoveryResolution) => void;
  grant?: unknown;
}) {
  const partitioned = () => partitionDecisionSummary(props.decision.request_summary);
  const isRecovery = () =>
    props.decision.request_kind === "indeterminate_recovery" ||
    props.decision.request_kind === "IndeterminateRecovery";
  const recoveryActions = () =>
    recoveryActionsFor(props.decision.request_summary ?? {});
  const summaryDraft = signal("人工确认：崩溃前的工具调用已完成");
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
          {isRecovery() ? "工具恢复裁决" : `审批请求 · ${props.decision.request_kind}`}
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
        <Each
          of={partitioned().remaining.filter(
            (item) => !(isRecovery() && item.key === "options"),
          )}
          key={(item) => item.key}
        >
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
          <View class="pt-1">
            <If
              when={isRecovery()}
              else={
                <View class="flex-row gap-2">
                  <Button
                    testID={DECISION_CARD_IDS.approve(props.decision.decision_token)}
                    label="批准"
                    variant="primary"
                    disabled={expired()}
                    onPress={props.onApprove}
                  />
                  <Button
                    testID={DECISION_CARD_IDS.deny(props.decision.decision_token)}
                    label="拒绝"
                    variant="secondary"
                    disabled={expired()}
                    onPress={props.onDeny}
                  />
                </View>
              }
            >
              {() => (
                <View class="gap-1">
                  <Text class="select-none text-xs text-muted-foreground">
                    请选择本次不确定工具调用的明确收口方式，不会自动当作已完成：
                  </Text>
                  <Each of={recoveryActions()} key={(action) => action}>
                    {(action) => (
                      <View class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1">
                        <Text class="select-none text-xs font-semibold text-foreground">
                          {RECOVERY_COPY[action()].label}
                        </Text>
                        <Text class="select-none text-xs text-muted-foreground">
                          {RECOVERY_COPY[action()].description}
                        </Text>
                        <If when={action() === "mark_completed"}>
                          {() => (
                            <Input
                              testID={DECISION_CARD_IDS.recoverySummary(
                                props.decision.decision_token,
                              )}
                              value={summaryDraft()}
                              placeholder="完成摘要"
                              onChange={({ value }) => summaryDraft.set(value)}
                            />
                          )}
                        </If>
                        <View class="flex-row pt-0.5">
                          <Button
                            testID={DECISION_CARD_IDS.recovery(
                              props.decision.decision_token,
                              action(),
                            )}
                            label={RECOVERY_COPY[action()].label}
                            variant={
                              action() === "mark_completed" ? "primary" : "secondary"
                            }
                            disabled={expired()}
                            onPress={() => {
                              const selected = action();
                              if (selected === "mark_completed") {
                                const summary = summaryDraft().trim();
                                props.onRecovery?.({
                                  action: selected,
                                  summary:
                                    summary || "人工确认：工具调用已完成",
                                });
                                return;
                              }
                              props.onRecovery?.({
                                action: selected as Exclude<
                                  RecoveryAction,
                                  "mark_completed"
                                >,
                              });
                            }}
                          />
                        </View>
                      </View>
                    )}
                  </Each>
                </View>
              )}
            </If>
          </View>
        )}
      </If>
    </FacetSurface>
  );
}
