// ~keep
// 统一对话流视图（TUI 与 Web 同源）：虚拟化 List + 粘底自动滚/脱底回底胶囊，按 role/toolRenderers 分发 6 个原子流模块。

import { computed, effect, List, platform, Text, View } from "nsh";
import { resolveToolRenderer } from "../registry";
import type { AppStore, TranscriptItem } from "../store";
import { Badge, Button, Icon, LAYOUT, safeHandler } from "../ui";
import { AssistantAndMermaidRow } from "./stream/AssistantAndMermaidRow";
import { DiffAndWriteRow } from "./stream/DiffAndWriteRow";
import { ExecAndCodeModeRow } from "./stream/ExecAndCodeModeRow";
import { SystemContextRow } from "./stream/SystemContextRow";
import {
  foldReadOnlyActivities,
  ToolsActivityGroupRow,
  ToolsAndActivityRow,
  type ActivityGroupEntry,
  type TranscriptGroupedEntry,
} from "./stream/ToolsAndActivityRow";
import { ImageLightboxDialog, UserAndMediaRow } from "./stream/UserAndMediaRow";

export const TRANSCRIPT_IDS = {
  item: (id: string) => `stream-item-${id}`,
  root: "transcript",
  jumpBar: "jump-to-bottom-bar",
  unreadCount: "unread-count",
  jumpToBottom: "jump-to-bottom",
} as const;

interface JumpListRef {
  scrollToEnd(options?: { animated?: boolean }): void;
  focus(): void;
}

function entryKey(entry: TranscriptGroupedEntry): string {
  return entry.kind === "activity_group" ? entry.id : entry.item.id;
}

type StreamRowKind =
  | "user"
  | "assistant"
  | "system"
  | "diff"
  | "exec"
  | "tool";

function StreamItemRow(props: { store: AppStore; item: () => TranscriptItem }) {
  const rowKind = computed<StreamRowKind>(() => {
    const item = props.item();
    if (item.role === "user") return "user";
    if (item.role === "assistant") return "assistant";
    if (item.role === "system" && item.systemKind === "indeterminate") return "exec";
    if (item.role === "system" || item.role === "epoch") return "system";
    const toolKind = resolveToolRenderer(item.wireName ?? "").kind;
    if (toolKind === "edit" || toolKind === "write") return "diff";
    if (toolKind === "exec" || toolKind === "codeMode") return "exec";
    return "tool";
  });

  return (
    <View testID={TRANSCRIPT_IDS.item(props.item().id)}>
      <If when={rowKind() === "user"}>
        {() => <UserAndMediaRow store={props.store} item={props.item} />}
      </If>
      <If when={rowKind() === "assistant"}>
        {() => <AssistantAndMermaidRow store={props.store} item={props.item} />}
      </If>
      <If when={rowKind() === "system"}>
        {() => <SystemContextRow store={props.store} item={props.item} />}
      </If>
      <If when={rowKind() === "diff"}>
        {() => <DiffAndWriteRow store={props.store} item={props.item} />}
      </If>
      <If when={rowKind() === "exec"}>
        {() => <ExecAndCodeModeRow store={props.store} item={props.item} />}
      </If>
      <If when={rowKind() === "tool"}>
        {() => <ToolsAndActivityRow store={props.store} item={props.item} />}
      </If>
    </View>
  );
}

export function Transcript(props: { store: AppStore }) {
  const isTerminal = platform.idiom === "terminal";
  let listRef: JumpListRef | null = null;

  const entries = computed<TranscriptGroupedEntry[]>(() => {
    const list: TranscriptGroupedEntry[] = [
      ...foldReadOnlyActivities(props.store.transcript()),
    ];
    const streaming = props.store.streamingText();
    const reasoning = props.store.reasoningText();
    const heartbeat = props.store.taskHeartbeat();
    if (streaming.length > 0 || reasoning.length > 0 || Boolean(heartbeat)) {
      const live: TranscriptItem = {
        id: "stream:live",
        role: "assistant",
        text: streaming,
        reasoningText: reasoning || undefined,
        modelId:
          props.store.activeEpoch()?.model_id ??
          props.store.models()?.default_model_id ??
          null,
        reasoningEffort: props.store.activeReasoningEffort(),
      };
      list.push({ kind: "item", item: live });
    }
    return list;
  });

  const pinned = computed(() => props.store.nav().context.isPinnedToBottom);
  const unread = computed(() => props.store.nav().context.unreadStreamCount);

  let lastCount: number | null = null;
  let lastEntryCount = 0;
  let userDetached = false;
  effect(() => {
    const count = entries().length;
    if (count !== lastEntryCount) {
      lastEntryCount = count;
      if (count > 0 && props.store.nav().context.isPinnedToBottom) {
        listRef?.scrollToEnd({ animated: false });
      }
    }
  });
  effect(() => {
    if (props.store.transcriptFocusRequest() > 0) {
      listRef?.focus();
    }
  });
  effect(() => {
    // ~keep 未读按对话条计数：流式增量只更新同一条 live 行，不随每个 token 递增未读。
    const liveActive =
      props.store.streamingText().length > 0 ||
      props.store.reasoningText().length > 0 ||
      props.store.taskHeartbeat() !== null;
    const count = props.store.transcript().length + (liveActive ? 1 : 0);
    if (lastCount !== null && count > lastCount) {
      props.store.dispatchNav({ type: "STREAM_APPEND" });
    }
    lastCount = count;
  });

  const handleScroll = safeHandler(
    (event: {
      offset: { x: number; y: number };
      contentSize: { width: number; height: number };
      size: { width: number; height: number };
    }) => {
      const distance =
        event.contentSize.height - (event.offset.y + event.size.height);
      if (distance > 8) {
        props.store.dispatchNav({ type: "SCROLL_DETACH" });
        userDetached = true;
      } else if (distance <= 4 && !pinned() && userDetached) {
        props.store.dispatchNav({ type: "JUMP_TO_BOTTOM" });
        userDetached = false;
      }
    },
  );

  const jumpToBottom = safeHandler(() => {
    props.store.dispatchNav({ type: "JUMP_TO_BOTTOM" });
    listRef?.scrollToEnd({ animated: true });
  });

  return (
    <View class="relative flex-1 min-h-0">
      <List
        testID={TRANSCRIPT_IDS.root}
        class="flex-1 focus-visible:outline-2 focus-visible:outline-ring"
        focusable
        onFocus={() => props.store.setFocusZone("transcript")}
        each={entries()}
        keyExtractor={(entry) => entryKey(entry)}
        contentClass={
          isTerminal
            ? "gap-4 py-2"
            : "gap-4 py-3 w-full max-w-4xl mx-auto"
        }
        fadingEdgeLength={isTerminal ? undefined : LAYOUT.streamFadingEdgePt}
        initialScrollAtEnd
        maintainVisibleContentPosition={{
          autoscrollToBottomThreshold: 24,
          animated: true,
        }}
        onScroll={handleScroll}
        ref={(node) => {
          listRef = node as JumpListRef;
        }}
      >
        {(item) => {
          const kind = computed(() => item().kind);
          // ~keep 轮次前留白落在用户行顶部，与 List 条目间距叠加，保持轮次间隙大于块内与 Agent 组内间距。
          const rowGap = computed(() => {
            const entry = item();
            return entry.kind === "item" && entry.item.role === "user"
              ? "px-3 pt-4 pb-1"
              : "px-3 py-1";
          });
          return (
            <View class={rowGap()}>
              <If when={kind() === "activity_group"}>
                {() => (
                  <ToolsActivityGroupRow
                    store={props.store}
                    group={() => item() as ActivityGroupEntry}
                  />
                )}
              </If>
              <If when={kind() === "item"}>
                {() => (
                  <StreamItemRow
                    store={props.store}
                    item={() =>
                      (item() as Extract<TranscriptGroupedEntry, { kind: "item" }>).item
                    }
                  />
                )}
              </If>
            </View>
          );
        }}
      </List>
      <If when={!pinned()}>
        {() => (
          <View
            testID={TRANSCRIPT_IDS.jumpBar}
            class={`flex-row items-center justify-end gap-2 ${
              isTerminal ? "px-3 pb-1" : ""
            }`}
            style={
              isTerminal
                ? undefined
                : { position: "absolute", right: 12, bottom: 8 }
            }
          >
            <If when={unread() > 0}>
              {() => <Badge testID={TRANSCRIPT_IDS.unreadCount} label={`${unread()} 条新动态`} tone="primary" subtle />}
            </If>
            <Button
              testID={TRANSCRIPT_IDS.jumpToBottom}
              accessibilityLabel="回到最新"
              variant="primary"
              size="sm"
              onPress={jumpToBottom}
            >
              <View class="flex-row items-center gap-1">
                <Icon name="arrowDown" tone="success" size="xs" />
                <Text class="select-none text-xs">回到最新</Text>
              </View>
            </Button>
          </View>
        )}
      </If>
      <ImageLightboxDialog store={props.store} />
    </View>
  );
}
