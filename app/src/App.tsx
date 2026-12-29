// ~keep
// 应用外壳：ErrorBoundary 保护 + S1/S2/S3 单真源路由 + 按 headerMode 渲染顶栏/Footer/ToastOverlay + onLayout 视口档位同步。

import { cleanup, effect, ErrorBoundary, keymap, Scroll, Text, View, windowSize } from "nsh";
import { COMMANDS } from "./commands";
import { headerModeFor, viewportClassFromCols } from "./navigation";
import type { InspectTab } from "./navigation";
import { ACTION_IDS } from "./keymap";
import { classifyInlineBanner } from "./selectors";
import { createAppStore, type AppStore } from "./store";
import type { SurfaceBlock } from "./protocol";
import { Composer } from "./components/Composer";
import { DecisionCard } from "./components/DecisionCard";
import { DockContainer, DockStageDropZone } from "./components/DockContainer";
import { EmptyState } from "./components/EmptyState";
import { Footer } from "./components/Footer";
import {
  BANNER_ACTION_LABEL,
  BANNER_ICON,
  inlineBannerInputFromStore,
  runBannerAction,
} from "./components/InlineBanner";
import { SurfaceCard } from "./components/SurfaceCard";
import { TopTabs } from "./components/TopTabs";
import { Transcript } from "./components/Transcript";
import { InspectWorkspace } from "./components/inspect/InspectWorkspace";
import { CommandPalette } from "./components/overlays/CommandPalette";
import { runCommand } from "./components/commandRunner";
import { EditorModal } from "./components/overlays/EditorModal";
import { HelpSheet } from "./components/overlays/HelpSheet";
import { ModelPicker } from "./components/overlays/ModelPicker";
import { ThreadsAndMcp } from "./components/overlays/ThreadsAndMcp";
import {
  Button,
  createInputAnchorHandle,
  Icon,
  INPUT_ANCHOR_CONTEXT,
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
  const ownsStore = !props.store;
  const store = props.store ?? createAppStore();
  const inputAnchor = createInputAnchorHandle();
  if (ownsStore) {
    cleanup(() => store.dispose());
  }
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

  const runCatalogCommand = (id: string) => {
    const command = COMMANDS.find((item) => item.id === id);
    if (command) runCommand(store, command, []);
  };

  const openInspectTab = (tab: InspectTab) => {
    if (screen() === "S3_Inspect") store.setInspectTab(tab);
    else store.dispatchNav({ type: "OPEN_INSPECT", tab });
  };

  const editFirstFollowUp = () => {
    const threadId = store.thread().thread_id;
    const first = store.followUpsFor(threadId)[0];
    if (!first) return;
    store.setComposerDraft(first.content);
    for (const ref of first.attachments ?? []) store.addComposerAttachment(ref);
    store.removeFollowUp(first.thread_id, first.id);
    store.requestComposerFocus();
  };

  const removeFirstFollowUp = () => {
    const threadId = store.thread().thread_id;
    const first = store.followUpsFor(threadId)[0];
    if (first) store.removeFollowUp(first.thread_id, first.id);
  };

  const bannerHandlers = {
    onOpenModel: () => store.dispatchNav({ type: "OPEN_OVERLAY", kind: "modelPicker" }),
    onOpenInspect: () =>
      store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" }),
    onReconnect: () => {
      void store.bootstrap();
    },
    onReviewRecovery: () =>
      store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" }),
  };
  const persistentNotices = () => {
    const banner = classifyInlineBanner(inlineBannerInputFromStore(store));
    if (!banner) return [];
    return [
      {
        id: banner.kind,
        tone: banner.tone,
        icon: BANNER_ICON[banner.kind],
        title: banner.title,
        detail: banner.detail,
        actionLabel: BANNER_ACTION_LABEL[banner.kind],
        onAction: () => runBannerAction(banner.kind, bannerHandlers),
      },
    ];
  };

  // ~keep 快捷键作用于最近交互且当前可见的 Dock；都不可见时退回记录边，由命令自身做 no-op。
  const shortcutDockEdge = (): "left" | "right" => {
    const active = store.activeDock();
    if (store.docks()[active].open) return active;
    const other = active === "left" ? "right" : "left";
    return store.docks()[other].open ? other : active;
  };

  const cycleDockView = () => {
    const edge = shortcutDockEdge();
    const slot = store.docks()[edge];
    if (!slot.open) return;
    const views = slot.group.views;
    if (views.length === 0) return;
    const current = slot.group.primary?.id ?? null;
    const index = views.findIndex((view) => view.id === current);
    const next = views[(index + 1) % views.length];
    if (next) store.switchDockView(edge, next.id);
  };

  const globalHandlers: Record<string, () => void> = {
    [ACTION_IDS.composerCancel]: () => {
      if (store.lightbox() !== null) {
        store.closeLightbox();
        return;
      }
      if (store.dockViewMenu() !== null) {
        store.closeDockViewMenu();
        return;
      }
      if (
        store.nav().overlay === "none" &&
        !store.nav().context.isRunning &&
        screen() !== "S3_Inspect" &&
        store.focusZone() === "transcript"
      ) {
        store.requestComposerFocus();
        return;
      }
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
    [ACTION_IDS.commandNew]: () => runCatalogCommand("new"),
    [ACTION_IDS.commandThreads]: () => runCatalogCommand("threads"),
    [ACTION_IDS.commandFork]: () => runCatalogCommand("fork"),
    [ACTION_IDS.commandModel]: () => runCatalogCommand("model"),
    [ACTION_IDS.commandCompact]: () => runCatalogCommand("compact"),
    [ACTION_IDS.commandMcp]: () => runCatalogCommand("mcp"),
    [ACTION_IDS.commandInspect]: () => runCatalogCommand("inspect"),
    [ACTION_IDS.commandTheme]: () => runCatalogCommand("theme"),
    [ACTION_IDS.commandHelp]: () => runCatalogCommand("help"),
    [ACTION_IDS.followUpEdit]: editFirstFollowUp,
    [ACTION_IDS.followUpRemove]: removeFirstFollowUp,
    [ACTION_IDS.toggleToolFold]: () => {
      store.toggleLatestToolFold();
    },
    [ACTION_IDS.focusCards]: () => {
      if (store.focusZone() === "transcript") {
        store.requestComposerFocus();
      } else {
        store.requestTranscriptFocus();
      }
    },
    [ACTION_IDS.inspectTraceAndDiff]: () => openInspectTab("traceAndDiff"),
    [ACTION_IDS.inspectPayloadViewer]: () => openInspectTab("payloadViewer"),
    [ACTION_IDS.inspectCompare]: () => openInspectTab("compare"),
    [ACTION_IDS.dockToggleLeft]: () => {
      store.toggleDock("left");
    },
    [ACTION_IDS.dockToggleRight]: () => {
      store.toggleDock("right");
    },
    [ACTION_IDS.dockViewMenu]: () => {
      const edge = shortcutDockEdge();
      if (!store.docks()[edge].open) return;
      const menu = store.dockViewMenu();
      if (menu && menu.edge === edge) {
        store.closeDockViewMenu();
      } else {
        store.openDockViewMenu(edge);
      }
    },
    [ACTION_IDS.dockNextView]: () => {
      cycleDockView();
    },
    [ACTION_IDS.dockSplit]: () => {
      const edge = shortcutDockEdge();
      if (store.docks()[edge].open) store.splitDockPane(edge);
    },
    [ACTION_IDS.dockMerge]: () => {
      const edge = shortcutDockEdge();
      if (store.docks()[edge].open) store.mergeDockPane(edge);
    },
    [ACTION_IDS.dockMove]: () => {
      const edge = shortcutDockEdge();
      if (store.docks()[edge].open) store.moveDockView(edge);
    },
    [ACTION_IDS.surfaceToggleChecklist]: () => {
      const surface = [...store.surfaces()]
        .reverse()
        .find((item) =>
          (item.blocks ?? []).some(
            (block) =>
              block.type === "checklist" &&
              (block.items ?? []).some((check) => !check.checked),
          ),
        );
      if (!surface) return;
      const block = (surface.blocks ?? []).find(
        (item): item is Extract<SurfaceBlock, { type: "checklist" }> =>
          item.type === "checklist" && (item.items ?? []).some((check) => !check.checked),
      );
      const target = block?.items.find((item) => !item.checked);
      if (!block || !target) return;
      void store.patchSurface(
        surface.surface_id,
        {
          type: "toggle_checklist",
          block_id: block.id,
          item_id: target.id,
          checked: true,
        },
        surface.revision,
      );
    },
    [ACTION_IDS.surfaceSubmitAction]: () => {
      const surface = [...store.surfaces()]
        .reverse()
        .find((item) => (item.actions ?? []).length > 0);
      const action = surface?.actions?.[0];
      if (surface && action) store.triggerSurfaceAction(surface, action);
    },
    [ACTION_IDS.dismiss]: () => {
      if (store.nav().overlay !== "none") {
        store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }
    },
  };

  // ~keep 键位表由单真源 store.keybindings 驱动，自定义后即时重绑。
  effect(() => {
    const rows = store.keybindings();
    const unbinds: Array<() => void> = [];
    for (const row of rows) {
      if (COMPOSER_HANDLED_ACTIONS.has(row.actionId)) continue;
      if (row.actionId === ACTION_IDS.dismiss && row.binding === "escape") continue;
      if (
        row.actionId === ACTION_IDS.composerSubmit ||
        row.actionId === ACTION_IDS.composerSteer
      ) {
        continue;
      }
      const handler = globalHandlers[row.actionId];
      if (!handler) continue;
      const guarded = () => {
        const overlay = store.nav().overlay;
        if (overlay !== "none" && overlay !== "completion") {
          const alwaysAllowed =
            row.actionId === ACTION_IDS.composerCancel ||
            row.actionId === ACTION_IDS.dismiss;
          if (alwaysAllowed) {
            handler();
            return;
          }
          const closePalette =
            row.actionId === ACTION_IDS.commandPalette && overlay === "commandPalette";
          if (!closePalette) return;
        }
        handler();
      };
      try {
        unbinds.push(
          keymap.bind(row.binding, safeHandler(guarded), {
            when: "always",
            // ~keep TUI TextInput 会把 Ctrl+G 视为离场键；逃生与编辑器快捷键必须在聚焦输入框或列表时先触发。
            overFocused:
              row.actionId === ACTION_IDS.composerEditorModal ||
              row.actionId === ACTION_IDS.composerCancel,
          }),
        );
      } catch {
        // ~keep 保留键与非法键位在入库校验阶段已拒绝，此处仅防御原生绑定异常。
      }
    }
    return () => {
      for (const unbind of unbinds) unbind();
    };
  });

  // ~keep 默认聚焦输入框时消费 Tab/Shift+Tab；S3_Inspect、浮层、视图选单或 F6 选择模式交由原生焦点遍历。
  effect(() => {
    if (store.nav().screen === "S3_Inspect") return;
    if (store.nav().overlay !== "none") return;
    if (store.dockViewMenu() !== null) return;
    if (store.focusZone() !== "composer") return;
    const consume = safeHandler(() => store.requestComposerFocus());
    const unbinds = [
      keymap.bind("tab", consume, { when: "always", overFocused: true }),
      keymap.bind("shift+tab", consume, { when: "always", overFocused: true }),
    ];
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
      <INPUT_ANCHOR_CONTEXT.Provider value={inputAnchor}>
      <View testID={APP_IDS.shell} class="flex-1 min-w-0 min-h-0 bg-background" onLayout={onLayout}>
        <TopTabs store={store} />
        <View class="flex-1 min-w-0 min-h-0 flex-row">
          <DockContainer store={store} edge="left" />
          <DockStageDropZone store={store}>
          <View class="flex-1 min-w-0 min-h-0">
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
          </DockStageDropZone>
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
          notices={persistentNotices}
          onDismiss={(id) => store.dismissToast(id)}
          headerVisible={() =>
            headerModeFor(store.nav().context.surface, store.nav().screen) !== "hidden"
          }
        />
      </View>
      </INPUT_ANCHOR_CONTEXT.Provider>
    </ErrorBoundary>
  );
}

function Conversation(props: { store: AppStore }) {
  return (
    <View class="flex-1">
      <Transcript store={props.store} />
      <If
        when={
          props.store.pendingDecisions().length > 0 ||
          props.store.surfaces().length > 0
        }
      >
        {() => (
          <Scroll
            class="px-3 pb-2"
            style={{ maxHeight: Math.max(120, Math.floor(windowSize().height * 0.45)) }}
          >
          <View class="w-full max-w-4xl mx-auto gap-4 pb-2">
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
                  onRecovery={(resolution) =>
                    props.store.resolveRecoveryDecision(
                      decision().decision_token,
                      resolution,
                    )
                  }
                />
              )}
            </Each>
            <Each of={props.store.surfaces()} key={(s) => s.surface_id}>
              {(surface) => (
                <SurfaceCard
                  payload={surface()}
                  readOnly={props.store.isReadOnly()}
                  onPatch={(surfaceId, patch, expectedRevision) =>
                    props.store.patchSurface(surfaceId, patch, expectedRevision)
                  }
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
          </Scroll>
        )}
      </If>
      <If when={!props.store.isReadOnly()}>
        {() => <Composer store={props.store} />}
      </If>
    </View>
  );
}
