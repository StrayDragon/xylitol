// ~keep
// Dock 挂件元数据单源：左右槽默认挂件、btw 预留槽与命令面板切换共用，避免两处硬编码漂移。

import type { DockWidget } from "../navigation";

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

export function widgetsForEdge(edge: "left" | "right"): readonly DockWidgetMeta[] {
  return DOCK_WIDGETS.filter((widget) => widget.slot === edge || widget.slot === "both");
}

export function primaryEdgeForWidget(id: string): "left" | "right" {
  const meta = dockWidgetMeta(id);
  return meta?.slot === "right" ? "right" : "left";
}
