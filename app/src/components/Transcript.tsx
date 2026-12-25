// ~keep
// 对话流与工具输出视图：展示用户/助手/工具/系统条目、实时流式输出与后续输入框。

import { Scroll, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import type { AppStore, TranscriptItem } from "../store";

const ROLE_LABEL: Record<TranscriptItem["role"], string> = {
  user: "你",
  assistant: "xylitol",
  tool: "工具",
  system: "系统",
  epoch: "里程碑",
};

export function Transcript(props: { store: AppStore }) {
  const draft = signal("");
  return (
    <View class="flex-1">
      <Scroll testID="transcript" class="flex-1">
        <View class="gap-2 px-3 py-2">
          <Each of={props.store.transcript()} key={(item) => item.id}>
            {(item) => (
              <View class="gap-0">
                <Text class="text-xs text-muted-foreground">
                  {item().title ? `${ROLE_LABEL[item().role]} · ${item().title}` : ROLE_LABEL[item().role]}
                </Text>
                <Text class={item().isError ? "text-sm text-destructive" : "text-sm text-foreground"}>
                  {item().text}
                </Text>
              </View>
            )}
          </Each>
          <If when={props.store.streamingText().length > 0}>
            {() => (
              <View testID="streaming-delta" class="gap-0">
                <Text class="text-xs text-muted-foreground">xylitol · 生成中</Text>
                <Text class="text-sm text-foreground">{props.store.streamingText()}</Text>
              </View>
            )}
          </If>
        </View>
      </Scroll>
      <View class="flex-row items-center gap-2 border-t border-border px-3 py-1">
        <Input
          testID="composer-input"
          class="flex-1 text-sm text-foreground"
          placeholder="继续输入…"
          value={draft()}
          submitBehavior="submit"
          onChange={({ value }) => draft.set(value)}
          onSubmit={({ text }) => {
            props.store.submit(text);
            draft.set("");
          }}
        />
      </View>
    </View>
  );
}
