// ~keep
// Dock 挂件元数据与页签估宽单源：默认页归属来自导航状态机，页签可见数按运行时测得宽度估算，命令面板与容器共用。

import type { DockWidget } from "../navigation";
import { LAYOUT } from "../ui";

export interface DockWidgetMeta {
  readonly id: DockWidget;
  readonly title: string;
  readonly tabLabel: string;
  readonly slot: "left" | "right" | "both";
  readonly description: string;
}

export const DOCK_WIDGETS: readonly DockWidgetMeta[] = Object.freeze([
  {
    id: "threads",
    title: "Threads",
    tabLabel: "Threads",
    slot: "left",
    description: "扁平会话列表",
  },
  {
    id: "mcpSkills",
    title: "MCP & Skills",
    tabLabel: "MCP",
    slot: "left",
    description: "MCP 服务与技能",
  },
  {
    id: "inspectSummary",
    title: "Inspect 摘要",
    tabLabel: "Inspect 摘要",
    slot: "right",
    description: "线程状态摘要",
  },
  {
    id: "activeSurface",
    title: "活跃卡片",
    tabLabel: "活跃卡片",
    slot: "right",
    description: "当前活动 Surface",
  },
  {
    id: "btwBranch",
    title: "btw",
    tabLabel: "btw",
    slot: "left",
    description: "旁路分支槽位（预留）",
  },
]);

export function dockWidgetMeta(id: string): DockWidgetMeta | null {
  return DOCK_WIDGETS.find((widget) => widget.id === id) ?? null;
}

export function primaryEdgeForWidget(id: string): "left" | "right" {
  const meta = dockWidgetMeta(id);
  return meta?.slot === "right" ? "right" : "left";
}

// ~keep 东亚宽字符按 2 列估算标签宽度，供页签溢出按运行时可用宽度测量。
export function labelCols(text: string): number {
  let cols = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    const wide =
      (code >= 0x1100 && code <= 0x115f) ||
      (code >= 0x2e80 && code <= 0xa4cf) ||
      (code >= 0xac00 && code <= 0xd7a3) ||
      (code >= 0xf900 && code <= 0xfaff) ||
      (code >= 0xfe30 && code <= 0xfe4f) ||
      (code >= 0xff00 && code <= 0xff60) ||
      (code >= 0xffe0 && code <= 0xffe6);
    cols += wide ? 2 : 1;
  }
  return cols;
}

export interface DockTabFit {
  readonly visiblePages: readonly DockWidget[];
  readonly overflowPages: readonly DockWidget[];
}

// ~keep 可见页签数量由运行时测得的页签行宽度决定：按标签估宽累加，至少保留一个可见页签，放得下全部时不出溢出菜单。
export function fitDockTabs(
  pages: readonly DockWidget[],
  availablePt: number,
): DockTabFit {
  if (pages.length === 0 || availablePt <= 0) {
    return { visiblePages: pages, overflowPages: [] };
  }
  const tabPt = (widget: DockWidget): number => {
    const meta = dockWidgetMeta(widget);
    return labelCols(meta?.tabLabel ?? widget) * LAYOUT.cellWidthPt + 16;
  };
  const totalPt = pages.reduce((sum, widget) => sum + tabPt(widget), 0);
  if (totalPt <= availablePt) {
    return { visiblePages: pages, overflowPages: [] };
  }
  const morePt = labelCols("更多(9)") * LAYOUT.cellWidthPt + 16;
  let budget = availablePt - morePt;
  let count = 0;
  for (const widget of pages) {
    if (budget - tabPt(widget) < 0) break;
    budget -= tabPt(widget);
    count += 1;
  }
  const visibleCount = Math.min(pages.length - 1, Math.max(1, count));
  return {
    visiblePages: pages.slice(0, visibleCount),
    overflowPages: pages.slice(visibleCount),
  };
}
