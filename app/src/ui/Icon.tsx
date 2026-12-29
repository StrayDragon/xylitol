// ~keep
// 跨端唯一图标组件：TUI 渲染三档字形（1-Cell Nerd Font -> Unicode -> ASCII）；Web/GUI 渲染 16x16 1.5px 几何 SVG，严禁用文本字符充当 GUI 图标。

import { Image, platform, Text, token } from "nsh";
import { icon, type IconName, type IconTier } from "./icons";
import { TONE_CLASSES, type SemanticTone } from "./tokens";

export type IconSize = "xs" | "sm" | "md";

const ICON_SIZE_PT: Readonly<Record<IconSize, number>> = Object.freeze({
  xs: 12,
  sm: 14,
  md: 16,
});

const SVG_PATHS: Readonly<Record<IconName, string>> = Object.freeze({
  brand: "M8 1.5L13.6 4.75V11.25L8 14.5L2.4 11.25V4.75Z",
  check: "M3 8.5L6.5 12L13 4.5",
  error: "M4 4L12 12M12 4L4 12",
  running: "M8 2A6 6 0 1 1 2.8 11",
  file: "M4 2H9.5L12.5 5V14H4Z M9.5 2V5H12.5",
  skill: "M8 2L9.6 6.4L14 8L9.6 9.6L8 14L6.4 9.6L2 8L6.4 6.4Z",
  branch: "M5 3V13M5 6C5 6 11 6 11 10V13M3.5 3A1.5 1.5 0 1 0 6.5 3A1.5 1.5 0 1 0 3.5 3",
  alert: "M8 2L14 13H2Z M8 6.5V9.5 M8 11.5V11.6",
  mcp: "M6 2V6M10 2V6M4 6H12V9A4 4 0 0 1 4 9Z M8 13V14.5",
  tool: "M10.5 3.5L12.5 5.5L6.5 11.5L4 12L4.5 9.5Z",
  prompt: "M5.5 3.5L10.5 8L5.5 12.5",
  agent: "M5.5 3.5L10.5 8L5.5 12.5",
  expanded: "M3.5 6L8 10.5L12.5 6",
  collapsed: "M6 3.5L10.5 8L6 12.5",
  stripe: "M3 2V14",
  rule: "M2 8H14",
  aborted: "M8 2A6 6 0 1 0 8 14A6 6 0 1 0 8 2ZM4 12L12 4",
  ready: "M8 4A4 4 0 1 0 8 12A4 4 0 1 0 8 4Z",
  pending: "M8 4A4 4 0 1 0 8 12A4 4 0 1 0 8 4Z",
  surface: "M8 2L14 8L8 14L2 8Z",
  rewind: "M3.5 6.5H7.5M3.5 6.5V2.5M4 6.5A5 5 0 1 1 5 11.5",
  swap: "M3 5.5H13M10.5 3L13 5.5L10.5 8M13 10.5H3M5.5 8L3 10.5L5.5 13",
  promote: "M8 13V3M4.5 6.5L8 3L11.5 6.5",
  paused: "M5.5 3V13M10.5 3V13",
  edit: "M3 13H6L13 6L10 3L3 10Z",
  externalLink: "M9 3H13V7M13 3L7 9M11 9.5V13H3V5H6.5",
  dockLeft: "M3.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z M6.5 2.5V13.5",
  dockRight: "M3.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z M9.5 2.5V13.5",
  dockLeftOpen: "M3.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z M6.5 2.5V13.5",
  dockRightOpen: "M3.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z M9.5 2.5V13.5",
  dockViews: "M3 4.5H13M3 8H13M3 12H13",
  close: "M4 4L12 12M12 4L4 12",
  moveRight: "M3 8H13M9 4L13 8L9 12",
  moveLeft: "M13 8H3M7 4L3 8L7 12",
  splitPane: "M2.5 3H13.5V13H2.5Z M2.5 8H13.5",
  pagePrev: "M9.5 3.5L5 8L9.5 12.5",
  pageNext: "M6.5 3.5L11 8L6.5 12.5",
  arrowDown: "M8 3V13M4.5 9.5L8 13L11.5 9.5",
});

const DOCK_OPEN_FILLS: Readonly<Partial<Record<IconName, string>>> = Object.freeze({
  dockLeftOpen:
    '<path d="M3.5 2.5H6.5V13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z" fill="currentColor" fill-opacity="0.3" stroke="none"/>',
  dockRightOpen:
    '<path d="M9.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H9.5Z" fill="currentColor" fill-opacity="0.3" stroke="none"/>',
});

export function iconSvgMarkup(name: IconName): string {
  const fill = name === "ready" ? "currentColor" : "none";
  const body = `${DOCK_OPEN_FILLS[name] ?? ""}<path d="${SVG_PATHS[name]}"/>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="${fill}" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">${body}</svg>`;
}

function svgDataUri(name: IconName): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(iconSvgMarkup(name))}`;
}

export interface UiIconProps {
  name: IconName;
  tone?: SemanticTone;
  size?: IconSize;
  iconTier?: IconTier;
  testID?: string;
  accessibilityLabel?: string;
}

export function Icon(props: UiIconProps) {
  const isTerminal = platform.idiom === "terminal";
  const tone = () => TONE_CLASSES[props.tone ?? "neutral"];

  if (isTerminal) {
    return (
      <Text
        testID={props.testID}
        accessibilityLabel={props.accessibilityLabel}
        class={`select-none text-xs ${tone().text}`}
      >
        {icon(props.name, props.iconTier)}
      </Text>
    );
  }

  const px = () => ICON_SIZE_PT[props.size ?? "sm"];
  return (
    <Image
      testID={props.testID}
      src={svgDataUri(props.name)}
      accessibilityLabel={props.accessibilityLabel}
      accessibilityElementsHidden={props.accessibilityLabel ? undefined : true}
      style={{
        width: px(),
        height: px(),
        tintColor: token(tone().tokenKey as never),
      }}
    />
  );
}
