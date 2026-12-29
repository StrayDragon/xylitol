// ~keep
// V1.0 命令执行器：命令面板与 Composer 斜杠输入共用同一套薄动作分派，不直调 HostTransport。

import type { CommandDefinition } from "../commands";
import type { InspectTab } from "../navigation";
import type { AppStore, ThemeMode } from "../store";
import { formatCompactionRatio } from "../compaction";
import { dockWidgetMeta, primaryEdgeForWidget } from "./dockWidgets";

const INSPECT_TABS: readonly InspectTab[] = Object.freeze([
  "traceAndDiff",
  "payloadViewer",
  "compare",
]);

function parseThemeMode(value: string | undefined): ThemeMode | null {
  if (value === "light" || value === "dark" || value === "system") return value;
  return null;
}

function visibleDockEdge(store: AppStore): "left" | "right" | null {
  const active = store.activeDock();
  if (store.docks()[active].open) return active;
  const other = active === "left" ? "right" : "left";
  return store.docks()[other].open ? other : null;
}

export function runCommand(
  store: AppStore,
  command: CommandDefinition,
  args: readonly string[] = [],
): void {
  const argText = args.join(" ").trim();
  switch (command.id) {
    case "new": {
      void store.newThread({ title: argText || null }).then((created) => {
        if (!created) return;
        store.dispatchNav({ type: "NEW_THREAD" });
        store.pushToast("已新建线程", "success");
      });
      return;
    }
    case "threads":
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "threadsAndMcp" });
      void store.refreshThreads();
      return;
    case "fork": {
      const parent = store.thread();
      void store
        .newThread({
          parent_thread_id: parent.thread_id,
          fork_at_seq: parent.head_thread_seq,
          title: argText || null,
        })
        .then((created) => {
          if (!created) return;
          store.dispatchNav({ type: "FORK_THREAD" });
          store.pushToast("已从当前线程分叉", "success");
        });
      return;
    }
    case "model":
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "modelPicker" });
      void store.refreshModels();
      return;
    case "compact": {
      const progressId = store.pushToast("正在压缩上下文…", "info", 0);
      void store.compactEpoch(argText || undefined).then((response) => {
        store.dismissToast(progressId);
        if (!response) return;
        const approx = response.tokens_approximate ? "约 " : "";
        store.pushToast(
          `上下文已压缩 ${approx}${Math.round(response.tokens_before)} → ${approx}${Math.round(response.tokens_after)} tokens · ${formatCompactionRatio(response.ratio)}`,
          "success",
        );
      });
      return;
    }
    case "mcp":
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "threadsAndMcp" });
      return;
    case "inspect": {
      const requested = args[0];
      const tab = INSPECT_TABS.find((item) => item === requested) ?? "traceAndDiff";
      store.dispatchNav({ type: "OPEN_INSPECT", tab });
      return;
    }
    case "theme": {
      const requested = parseThemeMode(args[0]);
      const current = store.themeMode();
      const next: ThemeMode =
        requested ?? (current === "system" ? "dark" : current === "dark" ? "light" : "system");
      store.setThemeMode(next);
      store.pushToast(`主题：${next}`, "info");
      return;
    }
    case "dock": {
      const action = (args[0] ?? "").toLowerCase();
      const view = args[1];
      if (action === "view") {
        if (!view || !dockWidgetMeta(view)) {
          store.pushToast("用法：/dock view <view>，如 /dock view files", "warning");
          return;
        }
        store.openDockView(view, primaryEdgeForWidget(view));
        return;
      }
      const edge = visibleDockEdge(store);
      if (!edge) {
        store.pushToast("当前没有可见的 Dock", "warning");
        return;
      }
      if (action === "split") {
        if (view && !dockWidgetMeta(view)) {
          store.pushToast("未知 Dock 视图：" + view, "warning");
          return;
        }
        store.splitDockPane(edge, view);
        return;
      }
      if (action === "merge") {
        store.mergeDockPane(edge);
        return;
      }
      if (action === "move") {
        store.moveDockView(edge);
        return;
      }
      if (action === "menu") {
        store.openDockViewMenu(edge);
        return;
      }
      store.pushToast("用法：/dock <view|split|merge|move|menu> [view]", "warning");
      return;
    }
    case "split": {
      const edge = visibleDockEdge(store);
      if (!edge) {
        store.pushToast("当前没有可见的 Dock", "warning");
        return;
      }
      const view = args[0];
      if (view && !dockWidgetMeta(view)) {
        store.pushToast("未知 Dock 视图：" + view, "warning");
        return;
      }
      store.splitDockPane(edge, view);
      return;
    }
    case "merge": {
      const edge = visibleDockEdge(store);
      if (!edge) {
        store.pushToast("当前没有可见的 Dock", "warning");
        return;
      }
      store.mergeDockPane(edge);
      return;
    }
    case "help":
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "helpSheet" });
      return;
    default:
      store.pushToast(`未知命令：${command.name}`, "error");
  }
}
