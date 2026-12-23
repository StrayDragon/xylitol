// ~keep
// 可折叠 [[ContextEpoch]] 里程碑卡片（OT3 默认静默 + 可按需审视 [[EpochRollup]]）。

import { signal, Text, View } from "nsh";
import { Collapsible } from "nsh/base";
import type { ContextEpochProjection } from "../protocol";

export function EpochCard(props: { epoch: ContextEpochProjection; label: string }) {
  const open = signal(false);
  return (
    <Collapsible
      testID="epoch-card"
      open={open()}
      class="rounded-md border border-border"
      content={
        <View class="gap-1 px-3 pb-2">
          <If when={props.epoch.rollup.goal.length > 0}>
            {() => (
              <Text class="text-xs text-muted-foreground">
                {`目标 ${props.epoch.rollup.goal}`}
              </Text>
            )}
          </If>
          <Each of={props.epoch.rollup.decisions} key={(d) => d.id}>
            {(decision) => (
              <Text class="text-xs text-foreground">
                {`· ${decision().title}：${decision().rationale}`}
              </Text>
            )}
          </Each>
          <Each of={props.epoch.rollup.verifications} key={(v) => v.id}>
            {(ver) => (
              <Text class="text-xs text-foreground">
                {`${ver().status.state === "valid" ? "✓" : "✗"} ${ver().summary}`}
              </Text>
            )}
          </Each>
        </View>
      }
    >
      <View
        testID="epoch-trigger"
        role="button"
        accessibilityState={{ expanded: open() }}
        accessibilityLabel="里程碑卡片"
        class="flex-row items-center gap-2 px-3 py-1 active:opacity-70"
        onPress={() => open.set(!open())}
      >
        <Text class="text-xs text-muted-foreground">{open() ? "▾" : "▸"}</Text>
        <Text testID="epoch-title" class="text-sm text-foreground">
          {`[[ContextEpoch]] ${props.epoch.epoch_id} · seq ${props.epoch.start_seq}–${props.epoch.end_seq ?? "now"}`}
        </Text>
        <Text class="text-xs text-muted-foreground">{props.label}</Text>
      </View>
    </Collapsible>
  );
}
