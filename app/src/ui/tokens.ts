// ~keep
// UI 语义 Token 映射、公共浮层/列表选中类与终端网格常量：页面组件只能引用此处语义类，严禁散落裸色值。

export type SemanticTone = "neutral" | "primary" | "success" | "skill" | "warning" | "danger";

export interface ToneClasses {
  readonly text: string;
  readonly stripeText: string;
  readonly stripeBorder: string;
  readonly stripeTerminalBorder: string;
  readonly stripeBg: string;
  readonly badgeBg: string;
  readonly badgeText: string;
  readonly softBg: string;
  readonly tokenKey:
    | "foreground"
    | "primary"
    | "success"
    | "skill"
    | "warning"
    | "destructive";
}

export const TONE_CLASSES: Readonly<Record<SemanticTone, ToneClasses>> = Object.freeze({
  neutral: Object.freeze({
    text: "text-foreground",
    stripeText: "text-muted-foreground",
    stripeBorder: "border-l-2 border-border",
    stripeTerminalBorder: "border-l border-border",
    stripeBg: "bg-border",
    badgeBg: "bg-muted",
    badgeText: "text-muted-foreground",
    softBg: "bg-muted",
    tokenKey: "foreground",
  }),
  primary: Object.freeze({
    text: "text-primary",
    stripeText: "text-primary",
    stripeBorder: "border-l-2 border-primary",
    stripeTerminalBorder: "border-l border-primary",
    stripeBg: "bg-primary",
    badgeBg: "bg-primary",
    badgeText: "text-primary-foreground",
    softBg: "bg-primary/10",
    tokenKey: "primary",
  }),
  success: Object.freeze({
    text: "text-success",
    stripeText: "text-success",
    stripeBorder: "border-l-2 border-success",
    stripeTerminalBorder: "border-l border-success",
    stripeBg: "bg-success",
    badgeBg: "bg-success",
    badgeText: "text-success-foreground",
    softBg: "bg-success/10",
    tokenKey: "success",
  }),
  skill: Object.freeze({
    text: "text-skill",
    stripeText: "text-skill",
    stripeBorder: "border-l-2 border-skill",
    stripeTerminalBorder: "border-l border-skill",
    stripeBg: "bg-skill",
    badgeBg: "bg-skill",
    badgeText: "text-skill-foreground",
    softBg: "bg-skill/10",
    tokenKey: "skill",
  }),
  warning: Object.freeze({
    text: "text-warning",
    stripeText: "text-warning",
    stripeBorder: "border-l-2 border-warning",
    stripeTerminalBorder: "border-l border-warning",
    stripeBg: "bg-warning",
    badgeBg: "bg-warning",
    badgeText: "text-warning-foreground",
    softBg: "bg-warning/10",
    tokenKey: "warning",
  }),
  danger: Object.freeze({
    text: "text-destructive",
    stripeText: "text-destructive",
    stripeBorder: "border-l-2 border-destructive",
    stripeTerminalBorder: "border-l border-destructive",
    stripeBg: "bg-destructive",
    badgeBg: "bg-destructive",
    badgeText: "text-destructive-foreground",
    softBg: "bg-destructive/10",
    tokenKey: "destructive",
  }),
});

// ~keep 公共表面样式（1A：列表选中行仅使用整行高亮色带 + 加粗，不在列表项左侧叠竖条；左侧 2px 竖条专留 FacetSurface）。
export const SURFACE_CLASSES = Object.freeze({
  popup: "rounded-(--radius) border border-border bg-popover p-1",
  listRow:
    "rounded-(--radius) px-2 py-1 hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring",
  listRowSelected:
    "rounded-(--radius) bg-accent px-2 py-1 font-semibold text-foreground focus-visible:outline-2 focus-visible:outline-ring",
});

// ~keep 终端默认 1 Cell = 8x16 pt；Web/GUI 顶底栏与 Dock 头部用 32pt 桌面紧凑标尺；缩略图下限 32pt 规避 nsh <=20pt 省略规则。
export const LAYOUT = Object.freeze({
  cellWidthPt: 8,
  cellHeightPt: 16,
  topTabsHeightPt: 16,
  desktopChromeBarPt: 32,
  resizeHandleHitPt: 8,
  narrowCols: 80,
  dockMinCols: 86,
  wideSplitCols: 120,
  imageThumbPt: 32,
  streamFadingEdgePt: 12,
});

export function chromeBarHeightPt(isTerminal: boolean): number {
  return isTerminal ? LAYOUT.cellHeightPt : LAYOUT.desktopChromeBarPt;
}

export function visibleMainCols(
  viewportCols: number,
  dockWidths: { readonly left: number; readonly right: number },
  leftVisible: boolean,
  rightVisible: boolean,
): number {
  const left = leftVisible ? dockWidths.left : 0;
  const right = rightVisible ? dockWidths.right : 0;
  return Math.max(0, viewportCols - left - right);
}

export function colsFromPoints(widthPt: number): number {
  if (!Number.isFinite(widthPt) || widthPt <= 0) return LAYOUT.narrowCols;
  return Math.floor(widthPt / LAYOUT.cellWidthPt);
}
