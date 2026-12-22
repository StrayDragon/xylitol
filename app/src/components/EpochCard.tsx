// ~keep
// 可折叠 [[ContextEpoch]] 里程碑卡片：OT3「默认静默 + 可按需审视」。
// 折叠状态是纯本地 signal，不落任何事实表。

import { signal, Text, View } from "nsh";
import { Collapsible } from "nsh/base";
import type { MockEpoch } from "../mock";

export function EpochCard(props: { epoch: MockEpoch }) {
  const open = signal(false);
  return (
    <Collapsible
      testID="epoch-card"
      open={open()}
      class="rounded-md border border-border"
      content={
        <View class="gap-1 px-3 pb-2">
          <Text class="text-xs text-muted-foreground">{`压缩策略 ${props.epoch.strategy}`}</Text>
          <Text class="text-xs text-muted-foreground">{`目标 ${props.epoch.artifacts.goal}`}</Text>
          {props.epoch.artifacts.decisions.map((decision) => (
            <Text class="text-xs text-foreground">{`· ${decision}`}</Text>
          ))}
          {props.epoch.artifacts.evidence.map((evidence) => (
            <Text class="text-xs text-foreground">{`✓ ${evidence}`}</Text>
          ))}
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
          {`[[ContextEpoch]] ${props.epoch.id} · seq ${props.epoch.startSeq}–${props.epoch.endSeq}`}
        </Text>
        <Text class="text-xs text-muted-foreground">上下文已压缩</Text>
      </View>
    </Collapsible>
  );
}
