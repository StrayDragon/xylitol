// ~keep
// C2f 系统与上下文压缩/交接事件行：事件驱动展示摘要、模型切换/回退/审批/取消微行与轮次收束。

import { computed, Text, View } from "nsh";
import { TextView } from "nsh/base";
import type { AppStore, TranscriptItem } from "../../store";
import { Button, FacetSurface, Icon } from "../../ui";
import {
  compactionMetadataFromRollup,
  compactionSummaryPreview,
  formatApproxTokens,
  formatCompactionRatio,
  formatCompactionUsage,
} from "../../compaction";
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

function epochTitle(item: TranscriptItem): string {
  if (item.epochKind === "handoff") return item.title ?? "上下文已交接";
  if (item.epochKind === "compacted") return "上下文已压缩";
  return item.title ?? "上下文事件";
}

function compactTokenLabel(value: number | undefined): string {
  if (typeof value !== "number" || !Number.isFinite(value)) return "约 — tok";
  if (value >= 1000) {
    const thousands = value / 1000;
    return `约 ${thousands.toFixed(1).replace(/\.0$/, "")}k tok`;
  }
  return `约 ${Math.round(value)} tok`;
}

function reductionLabel(ratio: number | undefined): string {
  if (typeof ratio !== "number" || !Number.isFinite(ratio)) return "";
  if (ratio >= 0 && ratio <= 1) {
    return `压缩比 ${Math.round((1 - ratio) * 100)}%`;
  }
  return `约为原上下文 ${Math.round(ratio * 100)}%`;
}

function epochHeadline(
  item: TranscriptItem,
  metadata: ReturnType<typeof compactionMetadataFromRollup>,
): string {
  const title = epochTitle(item);
  const current = metadata;
  if (
    current &&
    typeof current.tokens_before === "number" &&
    typeof current.tokens_after === "number"
  ) {
    return `${title} · ${compactTokenLabel(current.tokens_before)} → ${compactTokenLabel(current.tokens_after)}`;
  }
  return title;
}

export function SystemContextRow(props: {
  store: AppStore;
  item: () => TranscriptItem;
}) {
  const role = computed(() => props.item().role);
  const systemKind = computed(() => props.item().systemKind ?? "info");
  const createdAt = computed(() => formatClockTime(props.item().createdAtMs));
  const isEpoch = computed(() => role() === "epoch");
  const rowKey = computed(() => `epoch:${props.item().id}`);
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, rowKey())) return Boolean(map[rowKey()]);
    return false;
  };
  const rollup = computed(() => props.item().rollup ?? null);
  const metadata = computed(() => compactionMetadataFromRollup(rollup()));
  const epochLabel = computed(() => epochTitle(props.item()));
  const epochHeadlineText = computed(() => epochHeadline(props.item(), metadata()));
  const epochPanelTitle = computed(() =>
    props.item().epochKind === "handoff" ? "上下文交接摘要" : "上下文压缩摘要",
  );
  const epochReduction = computed(() => reductionLabel(metadata()?.ratio));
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
  const compactionSummary = computed(() => compactionSummaryPreview(metadata()));
  const compactionMetrics = computed(() => {
    const current = metadata();
    if (!current) return "";
    const parts: string[] = [];
    if (
      typeof current.tokens_before === "number" &&
      typeof current.tokens_after === "number"
    ) {
      parts.push(
        `${formatApproxTokens(current.tokens_before)} → ${formatApproxTokens(current.tokens_after)} tokens（估算）`,
      );
    }
    if (typeof current.ratio === "number") {
      parts.push(formatCompactionRatio(current.ratio));
    }
    if ((current.retained_user_turns ?? 0) > 0) {
      parts.push(`保留最近 ${current.retained_user_turns} 个用户轮次`);
    }
    return parts.join(" · ");
  });
  const compactionUsage = computed(() => {
    const current = metadata();
    if (!current?.usage) return "";
    return `摘要调用实际用量（API 返回）：${formatCompactionUsage(current.usage)}`;
  });
  const hasCompactionDetail = computed(
    () => metadata() !== null || (hasRollup() && !rollupEmpty()),
  );
  const isModelSwitch = computed(() => (props.item().text ?? "").startsWith("已切换模型"));
  const summary = computed(() => summaryText(props.item()));

  return (
    <View testID={STREAM_IDS.systemRow(props.item().id)} class="gap-1">
      <If when={isEpoch()}>
        {() => (
          <View testID={STREAM_IDS.epochRow(props.item().id)} class="gap-1">
            <Button
              testID={STREAM_IDS.epochTriggerFor(props.item().id)}
              variant="ghost"
              size="xs"
              class="w-full flex-row items-center gap-2 px-1.5 py-1"
              accessibilityLabel={epochLabel()}
              onPress={() => props.store.setItemExpanded(rowKey(), !isOpen())}
            >
              <View class="min-w-0 flex-1 border-t border-dashed border-border" />
              <View class="min-w-0 shrink-0 flex-row items-center gap-1.5">
                <Icon
                  name="brand"
                  tone={props.item().epochKind === "handoff" ? "skill" : "primary"}
                  size="xs"
                />
                <Text
                  class="select-none text-xs text-muted-foreground"
                  style={{ numberOfLines: 1 }}
                >
                  {epochHeadlineText()}
                </Text>
                <Icon
                  name={isOpen() ? "expanded" : "collapsed"}
                  tone="neutral"
                  size="xs"
                />
                <Text class="select-none text-xs text-muted-foreground">
                  {isOpen() ? "收起摘要" : "展开摘要"}
                </Text>
              </View>
              <View class="min-w-0 flex-1 border-t border-dashed border-border" />
            </Button>
            <If when={isOpen()}>
              {() => (
                <If
                  when={hasCompactionDetail()}
                  else={
                    <Text class="select-none text-xs text-muted-foreground">
                      暂无摘要明细
                    </Text>
                  }
                >
                  {() => {
                    const current = () => rollup();
                    return (
                      <FacetSurface
                        testID={STREAM_IDS.epochRollup(props.item().id)}
                        tone={props.item().epochKind === "handoff" ? "skill" : "primary"}
                        elevation="well"
                      >
                        <View class="gap-1">
                          <View class="flex-row items-center justify-between gap-2">
                            <Text class="select-none text-xs font-semibold text-foreground">
                              {epochPanelTitle()}
                            </Text>
                            <If when={epochReduction().length > 0}>
                              {() => (
                                <Text class="select-none text-xs text-muted-foreground">
                                  {epochReduction()}
                                </Text>
                              )}
                            </If>
                          </View>
                          <If when={metadata() !== null}>
                            {() => (
                              <View class="gap-1">
                                <If
                                  when={compactionSummary().length > 0}
                                  else={
                                    <Text class="select-none text-xs text-muted-foreground">
                                      摘要正文正在读取
                                    </Text>
                                  }
                                >
                                  {() => (
                                    <TextView
                                      markdown={compactionSummary()}
                                      selectable
                                      classes={{
                                        root: "text-xs text-foreground",
                                        codeBlock: "bg-surface-code",
                                        codeBlockCode: "text-xs",
                                      }}
                                    />
                                  )}
                                </If>
                                <If when={Boolean(metadata()?.summary_truncated)}>
                                  {() => (
                                    <Text class="select-none text-xs text-muted-foreground">
                                      摘要预览已截断，完整正文保存在交接记录与 Inspect 中。
                                    </Text>
                                  )}
                                </If>
                                <If when={compactionMetrics().length > 0}>
                                  {() => (
                                    <Text class="select-text text-xs text-muted-foreground">
                                      {compactionMetrics()}
                                    </Text>
                                  )}
                                </If>
                                <If when={compactionUsage().length > 0}>
                                  {() => (
                                    <Text class="select-text text-xs text-muted-foreground">
                                      {compactionUsage()}
                                    </Text>
                                  )}
                                </If>
                              </View>
                            )}
                          </If>
                          <If when={metadata() === null}>
                            {() => (
                              <View class="gap-1">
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
                                        name={
                                          verification().status.state === "valid"
                                            ? "check"
                                            : "error"
                                        }
                                        tone={
                                          verification().status.state === "valid"
                                            ? "success"
                                            : "danger"
                                        }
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
                            )}
                          </If>
                          <View class="flex-row flex-wrap items-center justify-between gap-2 pt-1">
                            <Text class="select-none text-xs text-muted-foreground">
                              原始对话记录仍完整保存
                            </Text>
                            <If when={metadata() !== null}>
                              {() => (
                                <Button
                                  testID={STREAM_IDS.compactionInspect(props.item().id)}
                                  label="在 Inspect 查看完整记录"
                                  variant="ghost"
                                  size="xs"
                                  onPress={() =>
                                    void props.store.openCompactionInspect(
                                      metadata()?.audit_cas_ref ?? null,
                                    )
                                  }
                                />
                              )}
                            </If>
                          </View>
                        </View>
                      </FacetSurface>
                    );
                  }}
                </If>
              )}
            </If>
          </View>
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
