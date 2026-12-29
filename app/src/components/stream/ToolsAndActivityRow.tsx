// ~keep
// C2c 读写与活动组原子行：连续只读活动组折叠、toolRenderers 分发、内置工具主前景色加粗与外部 MCP/$skill 紫晶色。

import { computed, Text, View } from "nsh";
import {
  groupTranscriptItems,
  summarizeToolCall,
  type GroupedTranscriptEntry,
} from "../../selectors";
import { resolveToolRenderer } from "../../registry";
import type { AppStore, TranscriptItem } from "../../store";
import {
  CollapsibleRow,
  Icon,
  type IconName,
  type SemanticTone,
} from "../../ui";
import { StreamBand } from "./StreamBand";
import { formatDuration, truncateOutput } from "./helpers";
import { STREAM_IDS } from "./ids";

export type TranscriptGroupedEntry = GroupedTranscriptEntry<TranscriptItem>;
export type ActivityGroupEntry = Extract<TranscriptGroupedEntry, { kind: "activity_group" }>;

export function foldReadOnlyActivities(
  items: readonly TranscriptItem[],
): TranscriptGroupedEntry[] {
  return groupTranscriptItems(items);
}

function isExternalTool(wireName: string): boolean {
  return (
    wireName.startsWith("mcp:") ||
    wireName.startsWith("$") ||
    wireName.startsWith("skill:")
  );
}

function toolStatusIcon(item: TranscriptItem): IconName {
  if (item.status === "aborted") return "aborted";
  if (item.isError) return "error";
  if (item.status === "running") return "running";
  if (item.status === "planned") return "pending";
  return "check";
}

function toolStatusTone(item: TranscriptItem, external: boolean): SemanticTone {
  if (item.status === "aborted") return "warning";
  if (item.isError) return "danger";
  if (external) return "skill";
  if (item.status === "running") return "primary";
  if (item.status === "planned") return "neutral";
  return "success";
}

export function ToolsAndActivityRow(props: {
  store: AppStore;
  item: () => TranscriptItem;
  // ~keep 组内嵌套行仅保留行内容，色带由外层活动组容器承担。
  nested?: boolean;
}) {
  const wireName = computed(() => props.item().wireName ?? "");
  const renderer = computed(() => resolveToolRenderer(wireName()));
  const external = computed(() => isExternalTool(wireName()));
  const titleTone = computed<SemanticTone>(() => (external() ? "skill" : "neutral"));
  const displayName = computed(() =>
    renderer().source === "extension" ? renderer().title : wireName() || "tool",
  );
  const summary = computed(() =>
    summarizeToolCall({
      wireName: wireName(),
      argumentsText: props.item().argumentsText,
      outputText: props.item().outputText,
      sideEffect: typeof props.item().sideEffect === "string" ? props.item().sideEffect : undefined,
      durationMs: props.item().durationMs,
      exitCode: props.item().exitCode ?? null,
    }),
  );
  const rowKey = computed(() => `tool:${props.item().toolCallId ?? props.item().id}`);
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, rowKey())) return Boolean(map[rowKey()]);
    return Boolean(props.item().expanded);
  };
  const meta = computed(() => {
    const parts: string[] = [];
    if (summary().meta) parts.push(summary().meta);
    const duration = formatDuration(props.item().durationMs);
    if (duration) parts.push(duration);
    return parts.join(" · ");
  });
  const detail = computed(() => summary().target);
  const outputTone = computed(() =>
    props.item().isError ? "text-destructive" : "text-muted-foreground",
  );
  // ~keep 错误/中止与成功完成属于高关注步骤，保留 2px 语义竖条；运行/排队等常规状态仅低对比色带。
  const attentionTone = computed<SemanticTone | null>(() => {
    if (props.item().status === "aborted") return "warning";
    if (props.item().isError) return "danger";
    if (props.item().status === "completed") return "success";
    return null;
  });

  return (
    <StreamBand
      testID={STREAM_IDS.toolRow(props.item().id)}
      striped={attentionTone() !== null}
      tone={attentionTone() ?? "neutral"}
      bare={props.nested}
    >
      <If when={renderer().kind === "surface"}>
        {() => (
          <View class="flex-row items-start gap-1.5 px-1.5 py-0.5">
            <Icon name="surface" tone="primary" size="xs" />
            <Text class="select-none text-xs font-semibold text-foreground">
              {displayName()}
            </Text>
            <Text class="select-text flex-1 text-xs text-muted-foreground">
              {summary().target}
            </Text>
          </View>
        )}
      </If>
      <If when={renderer().kind !== "surface"}>
        {() => (
          <CollapsibleRow
            testID={STREAM_IDS.toolCollapse(props.item().id)}
            triggerTestID={STREAM_IDS.toolTrigger(props.item().id)}
            open={isOpen()}
            title={displayName()}
            detail={detail()}
            meta={meta()}
            tone={titleTone()}
            statusIcon={toolStatusIcon(props.item())}
            statusTone={toolStatusTone(props.item(), external())}
            accessibilityLabel={`${displayName()} 工具调用`}
            onToggle={() => props.store.setItemExpanded(rowKey(), !isOpen())}
          >
            <View class="gap-1">
              <If when={Boolean(props.item().argumentsText)}>
                {() => (
                  <Text
                    testID={STREAM_IDS.toolArgs(props.item().id)}
                    class="select-text text-xs text-muted-foreground"
                  >
                    {truncateOutput(props.item().argumentsText ?? "", 1000)}
                  </Text>
                )}
              </If>
              <If when={Boolean(props.item().outputText)}>
                {() => (
                  <Text
                    testID={STREAM_IDS.toolOutput(props.item().id)}
                    class={`select-text text-xs ${outputTone()}`}
                  >
                    {truncateOutput(props.item().outputText ?? "", 2000)}
                  </Text>
                )}
              </If>
              <If
                when={
                  !props.item().argumentsText &&
                  !props.item().outputText
                }
              >
                {() => (
                  <Text class="select-none text-xs text-muted-foreground">
                    等待输出…
                  </Text>
                )}
              </If>
            </View>
          </CollapsibleRow>
        )}
      </If>
    </StreamBand>
  );
}

export function ToolsActivityGroupRow(props: {
  store: AppStore;
  group: () => ActivityGroupEntry;
}) {
  const groupKey = computed(() => props.group().id);
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, groupKey())) return Boolean(map[groupKey()]);
    return false;
  };
  const duration = computed(() => formatDuration(props.group().totalDurationMs));
  const groupComplete = computed(
    () =>
      props.group().items.length > 0 &&
      props.group().items.every(
        (item) => item.status === "completed" && !item.isError,
      ),
  );

  return (
    <StreamBand
      testID={STREAM_IDS.activityGroup(props.group().id)}
      striped={groupComplete()}
      tone="success"
    >
      <CollapsibleRow
        testID={STREAM_IDS.toolGroup(props.group().id)}
        triggerTestID={STREAM_IDS.toolGroupTrigger(props.group().id)}
        open={isOpen()}
        title={props.group().summaryLabel}
        meta={duration().length > 0 ? `· ${duration()}` : undefined}
        statusIcon="check"
        statusTone="success"
        accessibilityLabel="只读活动组"
        onToggle={() => props.store.setItemExpanded(groupKey(), !isOpen())}
      >
        <View class="gap-1 pl-2">
          <Each of={props.group().items} key={(item) => item.id}>
            {(item) => (
              <ToolsAndActivityRow store={props.store} item={item} nested />
            )}
          </Each>
        </View>
      </CollapsibleRow>
    </StreamBand>
  );
}
