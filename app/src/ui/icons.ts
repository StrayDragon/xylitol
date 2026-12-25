// ~keep
// 三档终端符号表：默认 Tier 1 激进 Nerd Font（实证 10 码位均为 1 Cell，不固定补尾随空格），依次回退 Unicode 与 7-bit ASCII。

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
  | "mcp"
  | "agent"
  | "prompt"
  | "expanded"
  | "collapsed"
  | "stripe"
  | "rule";

const NERD_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "\u{F02D9}",
  tool: "\u{F49E}",
  check: "\u{F49F}",
  error: "\u{F0772}",
  running: "\u{EB99}",
  file: "\u{F40D}",
  skill: "\u{F0483}",
  branch: "\u{F418}",
  mcp: "\u{F06A5}",
  agent: "\u{EB70}",
  prompt: "❯",
  expanded: "▾",
  collapsed: "▸",
  stripe: "▎",
  rule: "─",
});

const UNICODE_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "⬡",
  tool: "◆",
  check: "✓",
  error: "✕",
  running: "●",
  file: "◇",
  skill: "✦",
  branch: "⎇",
  mcp: "◈",
  agent: "▸",
  prompt: "❯",
  expanded: "▾",
  collapsed: "▸",
  stripe: "▎",
  rule: "─",
});

const ASCII_ICONS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "*",
  tool: "+",
  check: "ok",
  error: "err",
  running: "~",
  file: "@",
  skill: "$",
  branch: "git",
  mcp: "mcp",
  agent: ">",
  prompt: ">",
  expanded: "v",
  collapsed: ">",
  stripe: "|",
  rule: "-",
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
