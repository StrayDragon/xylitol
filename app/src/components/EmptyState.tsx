// ~keep
// 独立非持久起始空态（S1_Start）：全部经 src/ui/ 组装，首条输入同帧退场且永不写入历史流。

import { signal, Text, View } from "nsh";
import { THREAD_STATUS_LABEL, type AppStore } from "../store";
import { Button, FacetSurface, Input } from "../ui";

export function EmptyState(props: { store: AppStore }) {
  const draft = signal("");
  const submitDraft = (raw: string) => {
    props.store.submit(raw);
    props.store.dispatchNav({ type: "SUBMIT_PROMPT" });
    draft.set("");
  };

  return (
    <View testID="empty-state" class="flex-1 items-center justify-center gap-3 px-4">
      <Text class="select-none text-xs text-muted-foreground">
        Project
      </Text>
      <Text testID="empty-project" class="text-2xl font-semibold text-foreground">
        {props.store.project().name}
      </Text>
      <Text class="select-text text-xs text-muted-foreground">
        {props.store.project().root}
      </Text>
      <View class="mt-2 items-center gap-1">
        <Text testID="empty-thread" class="text-sm text-foreground">
          {`[[Thread]] ${props.store.thread().title ?? props.store.thread().thread_id}`}
        </Text>
        <Text class="select-none text-xs text-muted-foreground">
          {`状态 ${THREAD_STATUS_LABEL[props.store.thread().status]} · 首条输入即开始，不落历史流`}
        </Text>
      </View>
      <View class="mt-3 w-full max-w-xl">
        <FacetSurface tone="primary" elevation="well">
          <View class="flex-row items-center gap-2">
            <Input
              testID="empty-input"
              class="flex-1"
              placeholder="说说这次要做什么…"
              value={draft()}
              submitBehavior="submit"
              autoFocus
              onChange={({ value }) => draft.set(value)}
              onSubmit={({ text }) => submitDraft(text)}
            />
            <Button
              testID="empty-send"
              label="发送"
              variant="primary"
              size="md"
              onPress={() => submitDraft(draft())}
            />
          </View>
        </FacetSurface>
      </View>
    </View>
  );
}
