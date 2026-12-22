// ~keep
// 应用外壳：空态与对话流由 started 一处切换，Footer 常驻。
// 这里不持有任何 Host 连接或 Session 概念，等 CS 协议定稿后再接 [[ProtocolFacade]]。

import { Text, View } from "nsh";
import { createMockHarness, type MockHarness } from "./mock";
import { EmptyState } from "./components/EmptyState";
import { EpochCard } from "./components/EpochCard";
import { Footer } from "./components/Footer";
import { SurfaceCard } from "./components/SurfaceCard";
import { Transcript } from "./components/Transcript";

export function App(props: { harness?: MockHarness }) {
  const harness = props.harness ?? createMockHarness();
  return (
    <View class="flex-1 bg-background">
      <View class="flex-1">
        <If when={harness.started()} else={<EmptyState harness={harness} />}>
          {() => <Conversation harness={harness} />}
        </If>
      </View>
      <Footer harness={harness} />
    </View>
  );
}

function Conversation(props: { harness: MockHarness }) {
  return (
    <View class="flex-1">
      <Transcript harness={props.harness} />
      <View class="gap-2 px-3 pb-2">
        <EpochCard epoch={props.harness.epoch} />
        <If when={props.harness.surface()}>
          {(payload) => <SurfaceCard payload={payload()} onDecide={props.harness.decide} />}
        </If>
        <Text class="text-xs text-muted-foreground">输入已提交，Host 未接线，后续仅本地 Mock。</Text>
      </View>
    </View>
  );
}
