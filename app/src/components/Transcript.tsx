// ~keep
// 统一对话流视图（TUI 与 Web 同源）：负责消息流、流式输出与内联可折叠上下文摘要（原 EpochCard 已收口内联），不耦合输入器。

import { platform, Scroll, Text, View } from "nsh";
import type { AppStore, TranscriptItem } from "../store";
import { CollapsibleRow, LAYOUT } from "../ui";

const ROLE_LABEL: Record<TranscriptItem["role"], string> = {
  user: "你",
  assistant: "xylitol",
  tool: "工具",
  system: "系统",
  epoch: "上下文",
};

export function Transcript(props: { store: AppStore }) {
  const isTerminal = platform.idiom === "terminal";

  return (
    <View class="flex-1">
      <Scroll
        testID="transcript"
        class="flex-1"
        fadingEdgeLength={isTerminal ? undefined : LAYOUT.streamFadingEdgePt}
      >
        <View class="gap-2 px-3 py-2">
          <Each of={props.store.transcript()} key={(item) => item.id}>
            {(item) => (
              <View class="gap-0">
                <Text class="select-none text-xs text-muted-foreground">
                  {item().title
                    ? `${ROLE_LABEL[item().role]} · ${item().title}`
                    : ROLE_LABEL[item().role]}
                </Text>
                <Text
                  class={
                    item().isError
                      ? "select-text text-sm text-destructive"
                      : "select-text text-sm text-foreground"
                  }
                >
                  {item().text}
                </Text>
              </View>
            )}
          </Each>
          <If when={props.store.streamingText().length > 0}>
            {() => (
              <View testID="streaming-delta" class="gap-0">
                <Text class="select-none text-xs text-muted-foreground">
                  xylitol · 生成中
                </Text>
                <Text class="select-text text-sm text-foreground">
                  {props.store.streamingText()}
                </Text>
              </View>
            )}
          </If>
          <If when={props.store.activeEpoch()}>
            {(epoch) => {
              const rowId = () => `epoch:${epoch().epoch_id}`;
              return (
                <CollapsibleRow
                  testID="epoch-card"
                  triggerTestID="epoch-trigger"
                  open={props.store.isItemExpanded(rowId())}
                  title={`上下文摘要 · seq ${epoch().start_seq}–${epoch().end_seq ?? "now"}`}
                  meta={props.store.compactionLabel()}
                  accessibilityLabel="上下文摘要"
                  onToggle={() => props.store.toggleItemExpanded(rowId())}
                >
                  <View class="gap-1 py-1">
                    <If when={epoch().rollup.goal.length > 0}>
                      {() => (
                        <Text class="select-text text-xs text-muted-foreground">
                          {`目标 ${epoch().rollup.goal}`}
                        </Text>
                      )}
                    </If>
                    <Each of={epoch().rollup.decisions} key={(d) => d.id}>
                      {(decision) => (
                        <Text class="select-text text-xs text-foreground">
                          {`· ${decision().title}：${decision().rationale}`}
                        </Text>
                      )}
                    </Each>
                    <Each of={epoch().rollup.verifications} key={(v) => v.id}>
                      {(ver) => (
                        <Text class="select-text text-xs text-foreground">
                          {`${ver().status.state === "valid" ? "✓" : "✕"} ${ver().summary}`}
                        </Text>
                      )}
                    </Each>
                  </View>
                </CollapsibleRow>
              );
            }}
          </If>
        </View>
      </Scroll>
    </View>
  );
}
