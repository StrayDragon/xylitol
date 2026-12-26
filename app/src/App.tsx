// ~keep
// 应用外壳：ErrorBoundary 保护 + S1/S2/S3 单真源路由 + 按需 TopTabs/Footer/ToastOverlay + onLayout 视口档位同步。

import { effect, ErrorBoundary, signal, Text, View } from "nsh";
import { viewportClassFromCols } from "./navigation";
import { createAppStore, type AppStore } from "./store";
import { DecisionCard } from "./components/DecisionCard";
import { EmptyState } from "./components/EmptyState";
import { Footer } from "./components/Footer";
import { SurfaceCard } from "./components/SurfaceCard";
import { TopTabs } from "./components/TopTabs";
import { Transcript } from "./components/Transcript";
import {
  Button,
  FacetSurface,
  Icon,
  Input,
  ToastOverlay,
  colsFromPoints,
  safeHandler,
} from "./ui";

export function shouldShowConversation(store: AppStore): boolean {
  if (store.started()) return true;
  if (!store.isReadOnly()) return false;
  return (
    store.pendingDecisions().length > 0 ||
    store.surfaces().length > 0 ||
    store.transcript().length > 0
  );
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function App(props: { store?: AppStore }) {
  const store = props.store ?? createAppStore();
  void store.bootstrap();

  const screen = () => store.nav().screen;
  const onLayout = safeHandler(
    (event: { bounds: { size: { width: number } } }) => {
      const viewportClass = viewportClassFromCols(
        colsFromPoints(event.bounds.size.width),
      );
      if (store.nav().context.viewportClass !== viewportClass) {
        store.dispatchNav({ type: "RESIZE", viewportClass });
      }
    },
  );

  effect(() => {
    if (store.nav().screen === "S1_Start" && shouldShowConversation(store)) {
      store.dispatchNav({ type: "OPEN_THREAD" });
    }
  });

  return (
    <ErrorBoundary
      fallback={(error, reset) => (
        <View
          testID="app-error"
          class="flex-1 items-center justify-center gap-2 bg-background px-4"
        >
          <Icon name="error" tone="danger" size="md" />
          <Text class="select-none text-sm font-semibold text-destructive">
            界面渲染出错
          </Text>
          <Text class="select-text text-xs text-muted-foreground">
            {errorMessage(error)}
          </Text>
          <Button
            testID="app-error-retry"
            label="重试"
            variant="secondary"
            onPress={reset}
          />
        </View>
      )}
    >
      <View testID="app-shell" class="flex-1 bg-background" onLayout={onLayout}>
        <If when={screen() === "S3_Inspect"}>
          {() => <TopTabs store={store} />}
        </If>
        <View class="flex-1">
          <If when={screen() === "S1_Start" && !store.isReadOnly()}>
            {() => <EmptyState store={store} />}
          </If>
          <If when={screen() === "S1_Start" && store.isReadOnly()}>
            {() => (
              <View
                testID="viewer-empty"
                class="flex-1 items-center justify-center gap-2 px-4"
              >
                <Text class="select-none text-sm text-muted-foreground">
                  只读围观
                </Text>
                <Text class="select-none text-xs text-muted-foreground">
                  当前连接仅可查看对话与事实流，不能提交输入或审批决策
                </Text>
              </View>
            )}
          </If>
          <If when={screen() === "S2_Conversation"}>
            {() => <Conversation store={store} />}
          </If>
          <If when={screen() === "S3_Inspect"}>
            {() => <InspectPlaceholder />}
          </If>
        </View>
        <Footer store={store} />
        <ToastOverlay
          toasts={store.toasts}
          topTabsVisible={() => store.nav().context.topTabsVisible}
        />
      </View>
    </ErrorBoundary>
  );
}

function InspectPlaceholder() {
  return (
    <View
      testID="inspect-placeholder"
      class="flex-1 items-center justify-center gap-2 px-4"
    >
      <Icon name="brand" tone="primary" size="md" />
      <Text class="select-none text-sm font-semibold text-foreground">
        Inspect 代码工作视图
      </Text>
      <Text class="select-none text-xs text-muted-foreground">
        轨迹与变更、载荷 JSON 与并排对比将在此接入
      </Text>
    </View>
  );
}

function ComposerBar(props: { store: AppStore }) {
  const draft = signal("");
  const submit = (text: string) => {
    props.store.submit(text);
    draft.set("");
  };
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
          onSubmit={({ text }) => submit(text)}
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
              onApprove={() =>
                props.store.resolveDecision(decision().decision_token, true)
              }
              onDeny={() =>
                props.store.resolveDecision(decision().decision_token, false)
              }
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
