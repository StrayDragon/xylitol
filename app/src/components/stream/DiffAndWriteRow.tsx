// ~keep
// C2d 读写 Diff 原子行：DiffView 强制 classic 指示符、>=120 列 split/<120 列 unified，以及 write 新建文件预览。

import { computed, Text, View } from "nsh";
import { canShowDocks } from "../../navigation";
import { summarizeToolCall } from "../../selectors";
import type { AppStore, TranscriptItem } from "../../store";
import {
  CollapsibleRow,
  DiffCodeView,
  diffLayoutForCols,
  visibleMainCols,
  type IconName,
  type SemanticTone,
} from "../../ui";
import { StreamBand } from "./StreamBand";
import {
  formatDuration,
  lineCount,
  parseObject,
  stringField,
  truncateOutput,
} from "./helpers";
import { STREAM_IDS } from "./ids";

function statusIcon(item: TranscriptItem): IconName {
  if (item.status === "aborted") return "aborted";
  if (item.isError) return "error";
  if (item.status === "running") return "running";
  if (item.status === "planned") return "pending";
  return "check";
}

function statusTone(item: TranscriptItem): SemanticTone {
  if (item.status === "aborted") return "warning";
  if (item.isError) return "danger";
  if (item.status === "running") return "primary";
  if (item.status === "planned") return "neutral";
  return "success";
}

export function DiffAndWriteRow(props: { store: AppStore; item: () => TranscriptItem }) {
  const wireName = computed(() => props.item().wireName ?? "");
  const isWrite = computed(() => wireName() === "write");
  const displayName = computed(() => {
    const name = wireName();
    if (name === "edit_guided") return "edit";
    return name || "edit";
  });
  const args = computed(() => parseObject(props.item().argumentsText));
  const oldText = computed(() =>
    stringField(args(), ["old_string", "target", "old_text"]),
  );
  const newText = computed(() =>
    stringField(args(), ["new_string", "replacement", "new_text"]),
  );
  const content = computed(() => stringField(args(), ["content"]));
  const hasDiff = computed(() => oldText().length > 0 || newText().length > 0);
  const summary = computed(() =>
    summarizeToolCall({
      wireName: wireName(),
      argumentsText: props.item().argumentsText,
      outputText: props.item().outputText,
      durationMs: props.item().durationMs,
    }),
  );
  const rowKey = computed(() => `tool:${props.item().toolCallId ?? props.item().id}`);
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, rowKey())) return Boolean(map[rowKey()]);
    return Boolean(props.item().isError) || !isWrite();
  };
  const meta = computed(() => {
    const parts: string[] = [];
    if (summary().meta) parts.push(summary().meta);
    const duration = formatDuration(props.item().durationMs);
    if (duration) parts.push(duration);
    return parts.join(" · ");
  });
  const layout = computed(() => {
    const context = props.store.nav().context;
    const docks = props.store.docks();
    const canShow = canShowDocks(context);
    return diffLayoutForCols(
      visibleMainCols(
        context.viewportCols,
        props.store.dockWidths(),
        canShow && docks.left.open,
        canShow && docks.right.open,
      ),
    );
  });
  const diffHeight = computed(() => {
    const maxLines = Math.max(lineCount(oldText()), lineCount(newText()), 1);
    return Math.min(400, Math.max(60, (maxLines + 1) * 20));
  });
  const numberedContent = computed(() =>
    content()
      .split("\n")
      .map((line, index) => `${index + 1} | ${line}`)
      .join("\n"),
  );

  // ~keep 错误/中止与成功完成差异行保留 2px 语义竖条；运行/排队等常规差异行仅低对比色带。
  const attentionTone = computed<SemanticTone | null>(() => {
    if (props.item().status === "aborted") return "warning";
    if (props.item().isError) return "danger";
    if (props.item().status === "completed") return "success";
    return null;
  });

  return (
    <StreamBand
      testID={STREAM_IDS.diffRow(props.item().id)}
      striped={attentionTone() !== null}
      tone={attentionTone() ?? "neutral"}
    >
      <CollapsibleRow
        testID={STREAM_IDS.diffCollapse(props.item().id)}
        triggerTestID={STREAM_IDS.diffTrigger(props.item().id)}
        open={isOpen()}
        title={displayName()}
        detail={summary().target}
        meta={meta()}
        statusIcon={statusIcon(props.item())}
        statusTone={statusTone(props.item())}
        accessibilityLabel={`${displayName()} 差异`}
        onToggle={() => props.store.setItemExpanded(rowKey(), !isOpen())}
      >
        <If when={props.item().isError && (props.item().outputText ?? "").trim().length > 0}>
          {() => (
            <View class="bg-surface-code px-2 py-1">
              <Text
                class="select-text text-xs font-mono text-destructive"
              >
                {(props.item().outputText ?? "").trim()}
              </Text>
            </View>
          )}
        </If>
        <If when={isWrite()}>
          {() => (
            <View class="bg-surface-code px-2 py-1">
              <If
                when={content().length > 0}
                else={
                  <Text class="select-none text-xs text-muted-foreground">
                    空文件
                  </Text>
                }
              >
                {() => (
                  <Text
                    testID={STREAM_IDS.writePreview(props.item().id)}
                    class="select-text text-xs text-foreground"
                  >
                    {numberedContent()}
                  </Text>
                )}
              </If>
            </View>
          )}
        </If>
        <If when={!isWrite() && hasDiff()}>
          {() => (
            <DiffCodeView
              testID={STREAM_IDS.diffView(props.item().id)}
              layout={layout()}
              oldValue={oldText()}
              newValue={newText()}
              contextLines={3}
              expandAll
              style={{ height: diffHeight() }}
            />
          )}
        </If>
        <If when={!isWrite() && !hasDiff()}>
          {() => (
            <Text class="select-text text-xs text-muted-foreground">
              {truncateOutput(props.item().argumentsText ?? "", 1000) || "无差异参数"}
            </Text>
          )}
        </If>
      </CollapsibleRow>
    </StreamBand>
  );
}
