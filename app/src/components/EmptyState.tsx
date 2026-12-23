// ~keep
// 独立非持久空态：展示当前 Project 与已附着 [[Thread]] 摘要，首条输入同帧退场且永不写入历史流。

import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { THREAD_STATUS_LABEL, type AppStore } from "../store";

export function EmptyState(props: { store: AppStore }) {
  const draft = signal("");
  return (
    <View testID="empty-state" class="flex-1 items-center justify-center gap-3 px-4">
      <Text class="text-xs text-muted-foreground">Project</Text>
      <Text testID="empty-project" class="text-2xl font-semibold text-foreground">
        {props.store.project().name}
      </Text>
      <Text class="text-xs text-muted-foreground">{props.store.project().root}</Text>
      <View class="mt-2 items-center gap-1">
        <Text testID="empty-thread" class="text-sm text-foreground">
          {`[[Thread]] ${props.store.thread().title ?? props.store.thread().thread_id}`}
        </Text>
        <Text class="text-xs text-muted-foreground">
          {`状态 ${THREAD_STATUS_LABEL[props.store.thread().status]} · 首条输入即开始，不落历史流`}
        </Text>
      </View>
      <View class="mt-3 w-full max-w-xl flex-row items-center gap-2 rounded-md border border-border px-2">
        <Input
          testID="empty-input"
          class="flex-1 text-sm text-foreground"
          placeholder="说说这次要做什么…"
          value={draft()}
          submitBehavior="submit"
          autoFocus
          onChange={({ value }) => draft.set(value)}
          onSubmit={({ text }) => {
            props.store.submit(text);
            draft.set("");
          }}
        />
        <View
          testID="empty-send"
          role="button"
          accessibilityLabel="发送"
          class="px-2 py-1 rounded bg-primary active:opacity-70"
          onPress={() => {
            props.store.submit(draft());
            draft.set("");
          }}
        >
          <Text class="text-sm text-primary-foreground">发送</Text>
        </View>
      </View>
    </View>
  );
}
