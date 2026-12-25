// ~keep
// UI 语义 Token 映射与终端网格常量：页面组件只能引用此处定义的语义类，严禁散落裸色值。

export type SemanticTone = "neutral" | "primary" | "success" | "skill" | "warning" | "danger";

export interface ToneClasses {
  readonly text: string;
  readonly stripeText: string;
  readonly stripeBorder: string;
  readonly badgeBg: string;
  readonly badgeText: string;
}

export const TONE_CLASSES: Readonly<Record<SemanticTone, ToneClasses>> = Object.freeze({
  neutral: Object.freeze({
    text: "text-foreground",
    stripeText: "text-muted-foreground",
    stripeBorder: "border-l-2 border-border",
    badgeBg: "bg-muted",
    badgeText: "text-muted-foreground",
  }),
  primary: Object.freeze({
    text: "text-primary",
    stripeText: "text-primary",
    stripeBorder: "border-l-2 border-primary",
    badgeBg: "bg-primary",
    badgeText: "text-primary-foreground",
  }),
  success: Object.freeze({
    text: "text-success",
    stripeText: "text-success",
    stripeBorder: "border-l-2 border-success",
    badgeBg: "bg-success",
    badgeText: "text-success-foreground",
  }),
  skill: Object.freeze({
    text: "text-skill",
    stripeText: "text-skill",
    stripeBorder: "border-l-2 border-skill",
    badgeBg: "bg-skill",
    badgeText: "text-skill-foreground",
  }),
  warning: Object.freeze({
    text: "text-warning",
    stripeText: "text-warning",
    stripeBorder: "border-l-2 border-warning",
    badgeBg: "bg-warning",
    badgeText: "text-warning-foreground",
  }),
  danger: Object.freeze({
    text: "text-destructive",
    stripeText: "text-destructive",
    stripeBorder: "border-l-2 border-destructive",
    badgeBg: "bg-destructive",
    badgeText: "text-destructive-foreground",
  }),
});

// ~keep 终端默认 1 Cell = 8x16 pt；缩略图下限 32pt 规避 nsh <=20pt 图标省略规则。
export const LAYOUT = Object.freeze({
  cellWidthPt: 8,
  cellHeightPt: 16,
  topTabsHeightPt: 16,
  narrowCols: 80,
  dockMinCols: 86,
  wideSplitCols: 120,
  imageThumbPt: 32,
});

export function colsFromPoints(widthPt: number): number {
  if (!Number.isFinite(widthPt) || widthPt <= 0) return LAYOUT.narrowCols;
  return Math.floor(widthPt / LAYOUT.cellWidthPt);
}
