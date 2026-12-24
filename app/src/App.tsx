// ~keep
// 应用外壳：独立空态与对话流四件套由 started 一处切换，经 CS 协议桥（HostTransport）驱动。

import { Scroll, Text, View } from "nsh";
import { createAppStore, type AppStore } from "./store";
import type { PendingDecisionProjection } from "./protocol";
import { DecisionCard } from "./components/DecisionCard";
import { EmptyState } from "./components/EmptyState";
import { EpochCard } from "./components/EpochCard";
import { Footer } from "./components/Footer";
import { SurfaceCard } from "./components/SurfaceCard";
import { Transcript } from "./components/Transcript";

export function shouldShowConversation(store: AppStore): boolean {
  if (store.started()) return true;
  if (!store.isReadOnly()) return false;
  return (
    store.pendingDecisions().length > 0 ||
    store.surfaces().length > 0 ||
    store.transcript().length > 0
  );
}

export function App(props: { store?: AppStore }) {
  const store = props.store ?? createAppStore();
  void store.bootstrap();
  return (
    <View class="flex-1 bg-background">
      <View class="flex-1">
        <If when={shouldShowConversation(store)}>
          {() => <Conversation store={store} />}
        </If>
        <If when={!shouldShowConversation(store) && store.isReadOnly()}>
          {() => (
            <View testID="viewer-empty" class="flex-1 items-center justify-center gap-2 px-4">
              <Text class="text-sm text-muted-foreground">只读围观</Text>
              <Text class="text-xs text-muted-foreground">
                当前连接仅可查看对话与事实流，不能提交输入或审批决策
              </Text>
            </View>
          )}
        </If>
        <If when={!store.started() && !store.isReadOnly()}>
          {() => <EmptyState store={store} />}
        </If>
      </View>
      <Footer store={store} />
    </View>
  );
}

function ViewerTranscript(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <Scroll testID="transcript" class="flex-1">
        <View class="gap-2 px-3 py-2">
          <Each of={props.store.transcript()} key={(item) => item.id}>
            {(item) => (
              <View class="gap-0">
                <Text class="text-xs text-muted-foreground">
                  {item().title ? `${item().role} · ${item().title}` : item().role}
                </Text>
                <Text
                  class={
                    item().isError ? "text-sm text-destructive" : "text-sm text-foreground"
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
                <Text class="text-xs text-muted-foreground">xylitol · 生成中</Text>
                <Text class="text-sm text-foreground">{props.store.streamingText()}</Text>
              </View>
            )}
          </If>
        </View>
      </Scroll>
    </View>
  );
}

function ViewerDecisionCard(props: { decision: PendingDecisionProjection }) {
  return (
    <View
      testID={`decision-card-${props.decision.decision_token}`}
      class="gap-1 rounded-md border border-border px-3 py-2"
    >
      <Text testID="decision-title" class="text-sm font-semibold text-foreground">
        {`[[DecisionGate]] ${props.decision.request_kind}`}
      </Text>
      <Text class="text-xs text-muted-foreground">只读围观：不能批准或拒绝决策</Text>
    </View>
  );
}

function Conversation(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <If when={props.store.isReadOnly()} else={<Transcript store={props.store} />}>
        {() => <ViewerTranscript store={props.store} />}
      </If>
      <View class="gap-2 px-3 pb-2">
        <If when={props.store.activeEpoch()}>
          {(epoch) => <EpochCard epoch={epoch()} label={props.store.compactionLabel()} />}
        </If>
        <If when={!props.store.isReadOnly()}>
          {() => (
            <Each of={props.store.pendingDecisions()} key={(d) => d.decision_token}>
              {(decision) => (
                <DecisionCard
                  decision={decision()}
                  onApprove={() => props.store.resolveDecision(decision().decision_token, true)}
                  onDeny={() => props.store.resolveDecision(decision().decision_token, false)}
                />
              )}
            </Each>
          )}
        </If>
        <If when={props.store.isReadOnly()}>
          {() => (
            <Each of={props.store.pendingDecisions()} key={(d) => `readonly-${d.decision_token}`}>
              {(decision) => <ViewerDecisionCard decision={decision()} />}
            </Each>
          )}
        </If>
        <Each of={props.store.surfaces()} key={(s) => s.surface_id}>
          {(surface) => (
            <SurfaceCard
              payload={surface()}
              readOnly={props.store.isReadOnly()}
              onPatch={(surfaceId, patch, expectedRevision) => {
                void props.store.patchSurface(surfaceId, patch, expectedRevision);
              }}
              onAction={(current, action) =>
                props.store.triggerSurfaceAction(current, action)
              }
              onOpenRich={(current) => {
                void props.store.openRichView(current);
              }}
            />
          )}
        </Each>
      </View>
    </View>
  );
}
