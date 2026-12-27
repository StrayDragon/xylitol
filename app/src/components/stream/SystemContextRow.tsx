// ~keep
// C2f 系统与上下文摘要原子行：去抽象化上下文压缩/交接摘要、模型切换/回退/审批/取消微行与轮次收束。

import { computed, Text, View } from "nsh";
import type { AppStore, TranscriptItem } from "../../store";
import { Button, CollapsibleRow, FacetSurface, Icon } from "../../ui";
import { formatClockTime, formatDuration } from "./helpers";
import { STREAM_IDS } from "./ids";

function summaryText(item: TranscriptItem): string {
  const metrics = item.turnSummary;
  if (metrics) {
    const parts = ["已完成", `${metrics.steps} 步`];
    if (metrics.durationMs > 0) parts.push(formatDuration(metrics.durationMs));
    if (metrics.totalTokens > 0) {
      parts.push(`${(metrics.totalTokens / 1000).toFixed(1)}k tok`);
    }
    return parts.join(" · ");
  }
  return item.text || "已完成";
}

function isActiveEpochEntry(item: TranscriptItem): boolean {
  return item.id.startsWith("epoch-active:");
}

function epochTitle(item: TranscriptItem): string {
  if (isActiveEpochEntry(item)) return item.title ?? "上下文摘要";
  if (item.epochKind === "handoff") return "上下文已交接";
  if (item.epochKind === "compacted") return "上下文已压缩";
  return item.title ?? "上下文摘要";
}

export function SystemContextRow(props: {
  store: AppStore;
  item: () => TranscriptItem;
}) {
  const role = computed(() => props.item().role);
  const systemKind = computed(() => props.item().systemKind ?? "info");
  const createdAt = computed(() => formatClockTime(props.item().createdAtMs));
  const isEpoch = computed(() => role() === "epoch");
  const isActiveEpoch = computed(() => isActiveEpochEntry(props.item()));
  const rowKey = computed(() => `epoch:${props.item().id}`);
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, rowKey())) return Boolean(map[rowKey()]);
    return false;
  };
  const rollup = computed(() => props.item().rollup ?? null);
  const hasRollup = computed(() => Boolean(rollup()));
  const rollupEmpty = computed(() => {
    const current = rollup();
    if (!current) return true;
    return (
      (current.goal ?? "").length === 0 &&
      (current.progress?.length ?? 0) === 0 &&
      (current.decisions?.length ?? 0) === 0 &&
      (current.verifications?.length ?? 0) === 0 &&
      (current.open_questions?.length ?? 0) === 0
    );
  });
  const detail = computed(() => props.item().text ?? "");
  const isModelSwitch = computed(() => (props.item().text ?? "").startsWith("已切换模型"));
  const summary = computed(() => summaryText(props.item()));

  return (
    <View testID={STREAM_IDS.systemRow(props.item().id)} class="gap-1">
      <If when={isEpoch()}>
        {() => (
          <CollapsibleRow
            testID={
              isActiveEpoch()
                ? STREAM_IDS.epochCard
                : STREAM_IDS.epochRow(props.item().id)
            }
            triggerTestID={
              isActiveEpoch()
                ? STREAM_IDS.epochTrigger
                : STREAM_IDS.epochTriggerFor(props.item().id)
            }
            open={isOpen()}
            title={epochTitle(props.item())}
            detail={detail()}
            statusIcon="brand"
            statusTone={props.item().epochKind === "handoff" ? "skill" : "primary"}
            accessibilityLabel={epochTitle(props.item())}
            onToggle={() => props.store.setItemExpanded(rowKey(), !isOpen())}
          >
            <If
              when={hasRollup() && !rollupEmpty()}
              else={
                <Text class="select-none text-xs text-muted-foreground">
                  暂无摘要明细
                </Text>
              }
            >
              {() => {
                const current = () => rollup();
                return (
                  <View testID={STREAM_IDS.epochRollup(props.item().id)} class="gap-1 py-1">
                    <If when={(current()?.goal ?? "").length > 0}>
                      {() => (
                        <Text class="select-text text-xs text-muted-foreground">
                          {`目标 ${current()?.goal ?? ""}`}
                        </Text>
                      )}
                    </If>
                    <Each of={current()?.progress ?? []} key={(entry) => entry.id}>
                      {(entry) => (
                        <Text class="select-text text-xs text-foreground">
                          {`· ${entry().summary}`}
                        </Text>
                      )}
                    </Each>
                    <Each of={current()?.decisions ?? []} key={(entry) => entry.id}>
                      {(decision) => (
                        <Text class="select-text text-xs text-foreground">
                          {`· ${decision().title}：${decision().rationale}`}
                        </Text>
                      )}
                    </Each>
                    <Each of={current()?.verifications ?? []} key={(entry) => entry.id}>
                      {(verification) => (
                        <View class="flex-row items-center gap-1.5">
                          <Icon
                            name={verification().status.state === "valid" ? "check" : "error"}
                            tone={verification().status.state === "valid" ? "success" : "danger"}
                            size="xs"
                          />
                          <Text class="select-text text-xs text-foreground">
                            {verification().summary}
                          </Text>
                        </View>
                      )}
                    </Each>
                    <Each of={current()?.open_questions ?? []} key={(question) => question}>
                      {(question) => (
                        <Text class="select-text text-xs text-warning">
                          {`待确认：${question()}`}
                        </Text>
                      )}
                    </Each>
                  </View>
                );
              }}
            </If>
          </CollapsibleRow>
        )}
      </If>

      <If when={!isEpoch() && systemKind() === "turn_summary"}>
        {() => (
          <View
            testID={STREAM_IDS.turnSummary(props.item().id)}
            class="flex-row items-center justify-between gap-2 px-1.5 py-0.5"
          >
            <Text class="select-none text-xs text-muted-foreground">
              {`· ${summary()}`}
            </Text>
            <If when={createdAt().length > 0}>
              {() => (
                <Text class="select-none text-xs text-muted-foreground">{createdAt()}</Text>
              )}
            </If>
          </View>
        )}
      </If>

      <If when={!isEpoch() && systemKind() === "rewind"}>
        {() => (
          <FacetSurface tone="warning" elevation="well">
            <View class="flex-row items-center gap-1.5">
              <Icon name="rewind" tone="warning" size="xs" />
              <Text class="select-text text-xs text-warning">{props.item().text}</Text>
            </View>
          </FacetSurface>
        )}
      </If>

      <If when={!isEpoch() && systemKind() === "skill"}>
        {() => (
          <View class="flex-row items-center gap-1.5 px-1.5 py-0.5">
            <Icon name="skill" tone="skill" size="xs" />
            <Text class="select-text text-xs text-skill">{props.item().text}</Text>
          </View>
        )}
      </If>

      <If when={!isEpoch() && systemKind() === "error"}>
        {() => (
          <FacetSurface tone="danger" elevation="well">
            <View class="flex-row items-center justify-between gap-2">
              <View class="flex-row items-center gap-1.5">
                <Icon name="error" tone="danger" size="xs" />
                <Text class="select-text text-xs text-destructive">{props.item().text}</Text>
              </View>
              <If when={Boolean(props.item().errorRetryable)}>
                {() => (
                  <Button
                    testID={STREAM_IDS.retryStep(props.item().id)}
                    label="重试本步"
                    variant="secondary"
                    disabled={props.store.isReadOnly()}
                    onPress={() => props.store.submit("重试本步")}
                  />
                )}
              </If>
            </View>
          </FacetSurface>
        )}
      </If>

      <If
        when={
          !isEpoch() &&
          systemKind() !== "turn_summary" &&
          systemKind() !== "rewind" &&
          systemKind() !== "skill" &&
          systemKind() !== "error"
        }
      >
        {() => (
          <View
            testID={STREAM_IDS.systemMicro(props.item().id)}
            class="flex-row items-center justify-between gap-2 px-1.5 py-0.5"
          >
            <View class="flex-row items-center gap-1.5">
              <If when={isModelSwitch()}>
                {() => <Icon name="swap" tone="primary" size="xs" />}
              </If>
              <If when={!isModelSwitch() && systemKind() === "decision"}>
                {() => <Icon name="check" tone="success" size="xs" />}
              </If>
              <If when={!isModelSwitch() && systemKind() === "cancel"}>
                {() => <Icon name="paused" tone="warning" size="xs" />}
              </If>
              <If
                when={
                  !isModelSwitch() &&
                  systemKind() !== "decision" &&
                  systemKind() !== "cancel"
                }
              >
                {() => <Icon name="brand" tone="neutral" size="xs" />}
              </If>
              <Text
                class={
                  systemKind() === "decision"
                    ? "select-text text-xs text-foreground"
                    : systemKind() === "cancel"
                      ? "select-text text-xs text-warning"
                      : "select-text text-xs text-muted-foreground"
                }
              >
                {`· ${props.item().text}`}
              </Text>
            </View>
            <If when={createdAt().length > 0}>
              {() => (
                <Text class="select-none text-xs text-muted-foreground">{createdAt()}</Text>
              )}
            </If>
          </View>
        )}
      </If>
    </View>
  );
}
