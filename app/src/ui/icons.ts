// ~keep
// 三档终端符号表（对齐 Stitch G1）：默认 Tier 1 Nerd Font（实证 10 核心 PUA 均为 1 Cell，不补尾随空格），依次回退 Unicode 与 7-bit ASCII；全端严禁 Emoji（暂停固定用 ‖ U+2016）。

export type IconTier = "nerd" | "unicode" | "ascii";

export type IconName =
  | "brand"
  | "tool"
  | "check"
  | "error"
  | "running"
  | "file"
  | "skill"
  | "branch"
  | "alert"
  | "mcp"
  | "agent"
  | "prompt"
  | "expanded"
  | "collapsed"
  | "stripe"
  | "rule"
  | "aborted"
  | "ready"
  | "pending"
  | "surface"
  | "rewind"
  | "swap"
  | "promote"
  | "paused"
  | "edit"
  | "externalLink"
  | "dockLeft"
  | "dockRight"
  | "dockLeftOpen"
  | "dockRightOpen"
  | "dockViews"
  | "close"
  | "moveRight"
  | "moveLeft"
  | "splitPane"
  | "pagePrev"
  | "pageNext"
  | "arrowDown";

const NERD_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "\u{F02D9}",
  tool: "◆",
  check: "\u{F49E}",
  error: "\u{F52F}",
  running: "\u{F0772}",
  file: "\u{F40D}",
  skill: "\u{EC10}",
  branch: "\u{F418}",
  alert: "\u{F0ECC}",
  mcp: "\u{F06A5}",
  agent: "\u{EAB6}",
  prompt: "\u{EAB6}",
  expanded: "▾",
  collapsed: "▸",
  stripe: "▎",
  rule: "─",
  aborted: "⊘",
  ready: "●",
  pending: "○",
  surface: "◇",
  rewind: "↺",
  swap: "⇄",
  promote: "⇧",
  paused: "‖",
  edit: "✎",
  externalLink: "↗",
  dockLeft: "\u{F10AA}",
  dockRight: "\u{F10AB}",
  dockLeftOpen: "\u{F10AA}",
  dockRightOpen: "\u{F10AB}",
  dockViews: "≡",
  close: "\u{EA76}",
  moveRight: "\u{F0054}",
  moveLeft: "\u{F004D}",
  splitPane: "⊟",
  pagePrev: "‹",
  pageNext: "›",
  arrowDown: "↓",
});

const UNICODE_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "⬡",
  tool: "◆",
  check: "✓",
  error: "✕",
  running: "◉",
  file: "@",
  skill: "✦",
  branch: "⑂",
  alert: "◬",
  mcp: "◈",
  agent: "❯",
  prompt: "❯",
  expanded: "▾",
  collapsed: "▸",
  stripe: "▎",
  rule: "─",
  aborted: "⊘",
  ready: "●",
  pending: "○",
  surface: "◇",
  rewind: "↺",
  swap: "⇄",
  promote: "⇧",
  paused: "‖",
  edit: "✎",
  externalLink: "↗",
  dockLeft: "◧",
  dockRight: "◨",
  dockLeftOpen: "◩",
  dockRightOpen: "◪",
  dockViews: "≡",
  close: "×",
  moveRight: "→",
  moveLeft: "←",
  splitPane: "⊟",
  pagePrev: "‹",
  pageNext: "›",
  arrowDown: "↓",
});

const ASCII_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "*",
  tool: "+",
  check: "ok",
  error: "err",
  running: "..",
  file: "@",
  skill: "$",
  branch: "fork",
  alert: "!",
  mcp: "mcp",
  agent: ">",
  prompt: ">",
  expanded: "v",
  collapsed: ">",
  stripe: "|",
  rule: "-",
  aborted: "!",
  ready: "*",
  pending: "o",
  surface: "<>",
  rewind: "undo",
  swap: "<->",
  promote: "^",
  paused: "||",
  edit: "edit",
  externalLink: "->",
  dockLeft: "[| ]",
  dockRight: "[ |]",
  dockLeftOpen: "[<|]",
  dockRightOpen: "[|>]",
  dockViews: "=",
  close: "x",
  moveRight: "->",
  moveLeft: "<-",
  splitPane: "split",
  pagePrev: "<",
  pageNext: ">",
  arrowDown: "v",
});

export const ICON_TABLES: Readonly<Record<IconTier, Readonly<Record<IconName, string>>>> =
  Object.freeze({
    nerd: NERD_ICONS,
    unicode: UNICODE_ICONS,
    ascii: ASCII_ICONS,
  });

export const DEFAULT_ICON_TIER: IconTier = "nerd";

export function icon(name: IconName, tier: IconTier = DEFAULT_ICON_TIER): string {
  return ICON_TABLES[tier][name];
}
