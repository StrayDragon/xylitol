// ~keep
// 应用外壳：收口为统一 Transcript + 独立可隐藏 Composer + 3 屏幕调度外壳 + 全局右上角 ToastOverlay（旧 ViewerTranscript/ViewerDecisionCard/EpochCard 已移除）。

import { signal, Text, View } from "nsh";
import { createAppStore, type AppStore } from "./store";
import { DecisionCard } from "./components/DecisionCard";
import { EmptyState } from "./components/EmptyState";
import { Footer } from "./components/Footer";
import { SurfaceCard } from "./components/SurfaceCard";
import { Transcript } from "./components/Transcript";
import { FacetSurface, Input, ToastOverlay } from "./ui";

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
              <Text class="select-none text-sm text-muted-foreground">
                只读围观
              </Text>
              <Text class="select-none text-xs text-muted-foreground">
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
      <ToastOverlay
        toasts={store.toasts}
        topTabsVisible={() => store.nav().context.topTabsVisible}
      />
    </View>
  );
}

function ComposerBar(props: { store: AppStore }) {
  const draft = signal("");
  return (
    <View class="px-3 pb-1">
      <FacetSurface tone="primary" elevation="well">
        <Input
          testID="composer-input"
          class="flex-1"
          placeholder="继续输入…"
          value={draft()}
          submitBehavior="submit"
          onChange={({ value }) => draft.set(value)}
          onSubmit={({ text }) => {
            props.store.submit(text);
            draft.set("");
          }}
        />
      </FacetSurface>
    </View>
  );
}

function Conversation(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <Transcript store={props.store} />
      <View class="gap-2 px-3 pb-2">
        <Each of={props.store.pendingDecisions()} key={(d) => d.decision_token}>
          {(decision) => (
            <DecisionCard
              decision={decision()}
              readOnly={props.store.isReadOnly()}
              onApprove={() => props.store.resolveDecision(decision().decision_token, true)}
              onDeny={() => props.store.resolveDecision(decision().decision_token, false)}
            />
          )}
        </Each>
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
      <If when={!props.store.isReadOnly()}>
        {() => <ComposerBar store={props.store} />}
      </If>
    </View>
  );
}
