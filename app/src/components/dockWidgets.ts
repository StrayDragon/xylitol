// ~keep
// Dock 展示元数据与紧凑视图网格分页单源：默认归属来自 dockLayout，分页纯函数供容器与测试复用。

import {
  DOCK_VIEW_IDS,
  type DockEdge,
  type DockViewId,
} from "../dockLayout";

export interface DockWidgetMeta {
  readonly id: DockViewId;
  readonly title: string;
  readonly slot: DockEdge;
  readonly description: string;
}

export const DOCK_WIDGETS: readonly DockWidgetMeta[] = Object.freeze([
  { id: "threads", title: "Threads", slot: "left", description: "扁平会话列表" },
  { id: "mcp", title: "MCP & Skills", slot: "left", description: "MCP 服务与技能" },
  { id: "btw", title: "btw", slot: "left", description: "旁路分支槽位（预留）" },
  { id: "files", title: "Files", slot: "left", description: "项目文件列表" },
  { id: "outline", title: "Outline", slot: "left", description: "会话大纲" },
  { id: "tasks", title: "Tasks", slot: "left", description: "当前线程排队任务" },
  { id: "logs", title: "Logs", slot: "left", description: "工具与系统日志" },
  { id: "diffs", title: "Diffs", slot: "left", description: "工具变更摘要" },
  { id: "inspect", title: "Inspect 摘要", slot: "right", description: "线程状态摘要" },
  { id: "surface", title: "活跃卡片", slot: "right", description: "当前活动 Surface" },
]);

export function dockWidgetMeta(id: string): DockWidgetMeta | null {
  return DOCK_WIDGETS.find((widget) => widget.id === id) ?? null;
}

export function dockWidgetTitle(id: string): string {
  return dockWidgetMeta(id)?.title ?? id;
}

export function primaryEdgeForWidget(id: string): DockEdge {
  return dockWidgetMeta(id)?.slot ?? "left";
}

export function isKnownDockView(id: string): id is DockViewId {
  return (DOCK_VIEW_IDS as readonly string[]).includes(id);
}

export const DOCK_VIEW_GRID_COLUMNS = 2;
export const DOCK_VIEW_GRID_ROWS = 2;
export const DOCK_VIEW_GRID_PAGE_SIZE = DOCK_VIEW_GRID_COLUMNS * DOCK_VIEW_GRID_ROWS;

export interface DockViewGridPage {
  readonly page: number;
  readonly pageCount: number;
  readonly items: readonly DockWidgetMeta[];
  readonly rows: readonly (readonly DockWidgetMeta[])[];
  readonly canPrevious: boolean;
  readonly canNext: boolean;
}

export function dockViewPageCount(
  viewCount: number,
  pageSize: number = DOCK_VIEW_GRID_PAGE_SIZE,
): number {
  if (!Number.isFinite(viewCount) || viewCount <= 0) return 1;
  return Math.max(1, Math.ceil(viewCount / Math.max(1, pageSize)));
}

export function dockViewPageOf(
  views: readonly DockViewId[],
  viewId: DockViewId | null,
  pageSize: number = DOCK_VIEW_GRID_PAGE_SIZE,
): number {
  if (!viewId) return 0;
  const index = views.indexOf(viewId);
  if (index < 0) return 0;
  return Math.floor(index / Math.max(1, pageSize));
}

// ~keep 紧凑网格分页：固定 2 列，每页 2 行；页码越界钳制，首/尾页给出可禁用的 canPrevious/canNext。
export function paginateDockViews(
  views: readonly DockViewId[],
  page: number,
  options?: { columns?: number; rows?: number },
): DockViewGridPage {
  const columns = Math.max(1, options?.columns ?? DOCK_VIEW_GRID_COLUMNS);
  const rowsPerPage = Math.max(1, options?.rows ?? DOCK_VIEW_GRID_ROWS);
  const pageSize = columns * rowsPerPage;
  const pageCount = dockViewPageCount(views.length, pageSize);
  const safePage = Math.min(pageCount - 1, Math.max(0, Math.floor(page)));
  const start = safePage * pageSize;
  const items = views
    .slice(start, start + pageSize)
    .map((id) => dockWidgetMeta(id))
    .filter((meta): meta is DockWidgetMeta => meta !== null);
  const rows: DockWidgetMeta[][] = [];
  for (let index = 0; index < items.length; index += columns) {
    rows.push(items.slice(index, index + columns));
  }
  return {
    page: safePage,
    pageCount,
    items,
    rows,
    canPrevious: safePage > 0,
    canNext: safePage < pageCount - 1,
  };
}
