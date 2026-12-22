// ~keep
// 独立非持久空态：进入即展示 [[Workspace]] 与当前 [[Workstream]] 摘要，
// 首条输入同帧退场切入对话流，自身永不写入历史流。

import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { STREAM_LABEL, type MockHarness } from "../mock";

export function EmptyState(props: { harness: MockHarness }) {
  const draft = signal("");
  return (
    <View testID="empty-state" class="flex-1 items-center justify-center gap-3 px-4">
      <Text class="text-xs text-muted-foreground">[[Workspace]]</Text>
      <Text testID="empty-workspace" class="text-2xl font-semibold text-foreground">
        {`${props.harness.workspace.name}`}
      </Text>
      <Text class="text-xs text-muted-foreground">{props.harness.workspace.root}</Text>
      <View class="mt-2 items-center gap-1">
        <Text testID="empty-workstream" class="text-sm text-foreground">
          {`[[Workstream]] ${props.harness.workstream().title}`}
        </Text>
        <Text class="text-xs text-muted-foreground">
          {`状态 ${STREAM_LABEL[props.harness.workstream().state]} · 首条输入即开始，不落历史流`}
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
            props.harness.submit(text);
            draft.set("");
          }}
        />
        <View
          testID="empty-send"
          role="button"
          accessibilityLabel="发送"
          class="px-2 py-1 rounded bg-primary active:opacity-70"
          onPress={() => {
            props.harness.submit(draft());
            draft.set("");
          }}
        >
          <Text class="text-sm text-primary-foreground">发送</Text>
        </View>
      </View>
    </View>
  );
}
