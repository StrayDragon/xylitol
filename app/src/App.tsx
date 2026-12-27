// ~keep
// 应用外壳：ErrorBoundary 保护 + S1/S2/S3 单真源路由 + 按需 TopTabs/Footer/ToastOverlay + onLayout 视口档位同步。

import { effect, ErrorBoundary, keymap, Text, View } from "nsh";
import { viewportClassFromCols } from "./navigation";
import { ACTION_IDS } from "./keymap";
import { createAppStore, type AppStore } from "./store";
import { Composer } from "./components/Composer";
import { DecisionCard } from "./components/DecisionCard";
import { DockContainer } from "./components/DockContainer";
import { EmptyState } from "./components/EmptyState";
import { Footer } from "./components/Footer";
import {
  InlineBanner,
  exportGuideFromStore,
  inlineBannerInputFromStore,
} from "./components/InlineBanner";
import { SurfaceCard } from "./components/SurfaceCard";
import { TopTabs } from "./components/TopTabs";
import { Transcript } from "./components/Transcript";
import { InspectWorkspace } from "./components/inspect/InspectWorkspace";
import { CommandPalette } from "./components/overlays/CommandPalette";
import { EditorModal } from "./components/overlays/EditorModal";
import { HelpSheet } from "./components/overlays/HelpSheet";
import { ModelPicker } from "./components/overlays/ModelPicker";
import { ThreadsAndMcp } from "./components/overlays/ThreadsAndMcp";
import {
  Button,
  Icon,
  ToastOverlay,
  colsFromPoints,
  safeHandler,
} from "./ui";

export const APP_IDS = {
  error: "app-error",
  errorRetry: "app-error-retry",
  shell: "app-shell",
  viewerEmpty: "viewer-empty",
  viewerBadge: "viewer-badge",
} as const;

// ~keep Composer 自身动态注册的键位；App 只接其余全局动作，避免同键重复绑定。
const COMPOSER_HANDLED_ACTIONS: ReadonlySet<string> = new Set([
  ACTION_IDS.composerFollowUp,
  ACTION_IDS.composerNewline,
  ACTION_IDS.composerNewlineFallback,
  ACTION_IDS.composerHistoryPrev,
  ACTION_IDS.composerHistoryNext,
  ACTION_IDS.followUpPromote,
]);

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
      const cols = colsFromPoints(event.bounds.size.width);
      const viewportClass = viewportClassFromCols(cols);
      const context = store.nav().context;
      if (context.viewportClass !== viewportClass || context.viewportCols !== cols) {
        store.dispatchNav({ type: "RESIZE", viewportClass, cols });
      }
    },
  );

  const globalHandlers: Record<string, () => void> = {
    [ACTION_IDS.composerCancel]: () => {
      store.dispatchNav({ type: "ESC" });
    },
    [ACTION_IDS.commandPalette]: () => {
      if (store.nav().overlay === "commandPalette") {
        store.dispatchNav({ type: "CLOSE_OVERLAY" });
      } else {
        store.dispatchNav({ type: "OPEN_OVERLAY", kind: "commandPalette" });
      }
    },
    [ACTION_IDS.composerEditorModal]: () => {
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "editorModal" });
    },
    [ACTION_IDS.dockToggleLeft]: () => {
      store.toggleDock("left");
    },
    [ACTION_IDS.dockToggleRight]: () => {
      store.toggleDock("right");
    },
  };

  // ~keep 键位表由单真源 store.keybindings 驱动，自定义后即时重绑。
  effect(() => {
    const rows = store.keybindings();
    const unbinds: Array<() => void> = [];
    for (const row of rows) {
      if (COMPOSER_HANDLED_ACTIONS.has(row.actionId)) continue;
      if (row.actionId === ACTION_IDS.dismiss) continue;
      if (
        row.actionId === ACTION_IDS.composerSubmit ||
        row.actionId === ACTION_IDS.composerSteer
      ) {
        continue;
      }
      const handler = globalHandlers[row.actionId];
      if (!handler) continue;
      try {
        unbinds.push(keymap.bind(row.binding, safeHandler(handler), { when: "always" }));
      } catch {
        // ~keep 保留键与非法键位在入库校验阶段已拒绝，此处仅防御原生绑定异常。
      }
    }
    return () => {
      for (const unbind of unbinds) unbind();
    };
  });

  effect(() => {
    if (store.nav().screen === "S1_Start" && shouldShowConversation(store)) {
      store.dispatchNav({ type: "OPEN_THREAD" });
    }
  });

  return (
    <ErrorBoundary
      fallback={(error, reset) => (
        <View
          testID={APP_IDS.error}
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
            testID={APP_IDS.errorRetry}
            label="重试"
            variant="secondary"
            onPress={reset}
          />
        </View>
      )}
    >
      <View testID={APP_IDS.shell} class="flex-1 bg-background" onLayout={onLayout}>
        <If when={screen() === "S3_Inspect"}>
          {() => <TopTabs store={store} />}
        </If>
        <View class="flex-1 flex-row">
          <DockContainer store={store} edge="left" />
          <View class="flex-1">
            <If when={screen() === "S1_Start" && !store.isReadOnly()}>
              {() => <EmptyState store={store} />}
            </If>
            <If when={screen() === "S1_Start" && store.isReadOnly()}>
              {() => (
                <View
                  testID={APP_IDS.viewerEmpty}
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
              {() => <InspectWorkspace store={store} />}
            </If>
          </View>
          <DockContainer store={store} edge="right" />
        </View>
        <Footer store={store} />
        <If when={store.nav().overlay === "commandPalette"}>
          {() => <CommandPalette store={store} />}
        </If>
        <If when={store.nav().overlay === "modelPicker"}>
          {() => <ModelPicker store={store} />}
        </If>
        <If when={store.nav().overlay === "threadsAndMcp"}>
          {() => <ThreadsAndMcp store={store} />}
        </If>
        <If when={store.nav().overlay === "editorModal"}>
          {() => <EditorModal store={store} />}
        </If>
        <If when={store.nav().overlay === "helpSheet"}>
          {() => <HelpSheet store={store} />}
        </If>
        <ToastOverlay
          toasts={store.toasts}
          topTabsVisible={() => store.nav().context.topTabsVisible}
        />
      </View>
    </ErrorBoundary>
  );
}

function Conversation(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <InlineBanner
        input={inlineBannerInputFromStore(props.store)}
        exportGuide={exportGuideFromStore(props.store)}
        onOpenModel={() =>
          props.store.dispatchNav({ type: "OPEN_OVERLAY", kind: "modelPicker" })
        }
        onOpenInspect={() =>
          props.store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" })
        }
        onReconnect={() => {
          void props.store.bootstrap();
        }}
        onReviewRecovery={() =>
          props.store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" })
        }
        onExportCopied={() => {
          props.store.pushToast("已复制 export 提示", "success");
        }}
      />
      <Transcript store={props.store} />
      <If
        when={
          props.store.pendingDecisions().length > 0 ||
          props.store.surfaces().length > 0
        }
      >
        {() => (
          <View class="gap-4 px-3 pb-4">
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
                  frameTicket={props.store.frameTickets()[surface().surface_id] ?? null}
                  onRequestFrameTicket={(surfaceId) => {
                    void props.store.requestFrameTicket(surfaceId);
                  }}
                />
              )}
            </Each>
          </View>
        )}
      </If>
      <If when={!props.store.isReadOnly()}>
        {() => <Composer store={props.store} />}
      </If>
    </View>
  );
}
