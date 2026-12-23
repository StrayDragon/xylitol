// ~keep
// 应用外壳：独立空态与对话流四件套由 started 一处切换，经 CS 协议桥（HostTransport）驱动。

import { View } from "nsh";
import { createAppStore, type AppStore } from "./store";
import { DecisionCard } from "./components/DecisionCard";
import { EmptyState } from "./components/EmptyState";
import { EpochCard } from "./components/EpochCard";
import { Footer } from "./components/Footer";
import { SurfaceCard } from "./components/SurfaceCard";
import { Transcript } from "./components/Transcript";

export function App(props: { store?: AppStore }) {
  const store = props.store ?? createAppStore();
  void store.bootstrap();
  return (
    <View class="flex-1 bg-background">
      <View class="flex-1">
        <If when={store.started()} else={<EmptyState store={store} />}>
          {() => <Conversation store={store} />}
        </If>
      </View>
      <Footer store={store} />
    </View>
  );
}

function Conversation(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <Transcript store={props.store} />
      <View class="gap-2 px-3 pb-2">
        <If when={props.store.activeEpoch()}>
          {(epoch) => <EpochCard epoch={epoch()} label={props.store.compactionLabel()} />}
        </If>
        <Each of={props.store.pendingDecisions()} key={(d) => d.decision_token}>
          {(decision) => (
            <DecisionCard
              decision={decision()}
              onApprove={() => props.store.resolveDecision(decision().decision_token, true)}
              onDeny={() => props.store.resolveDecision(decision().decision_token, false)}
            />
          )}
        </Each>
        <Each of={props.store.surfaces()} key={(s) => s.surface_id}>
          {(surface) => <SurfaceCard payload={surface()} />}
        </Each>
      </View>
    </View>
  );
}
