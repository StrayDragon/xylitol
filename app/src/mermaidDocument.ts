// ~keep
// Mermaid 消息分段与稳定键：单次围栏扫描输出有序 Markdown/Mermaid 段，按 sourceHash + ordinal 固定 UI 态、按 source/宽度/通道固定渲染缓存。

export type MermaidChannel = "ascii" | "svg";

// ~keep 流式渲染节流与 TUI 列宽防抖标尺：落在 80–120ms 区间内，避免 token 级重排抖动。
export const MERMAID_STREAM_THROTTLE_MS = 100;
export const MERMAID_WIDTH_DEBOUNCE_MS = 120;

export interface MarkdownSegment {
  kind: "markdown";
  id: string;
  ordinal: number;
  text: string;
  atEnd: boolean;
}

export interface MermaidSegment {
  kind: "mermaid";
  id: string;
  ordinal: number;
  mermaidOrdinal: number;
  source: string;
  open: boolean;
  start: number;
  end: number;
}

export type AssistantSegment = MarkdownSegment | MermaidSegment;

export interface MermaidLayoutInput {
  viewportCols: number;
  docksVisible: boolean;
  leftOpen: boolean;
  rightOpen: boolean;
  leftWidth: number;
  rightWidth: number;
}

// ~keep 与原实现一致的留白预算：List 行、正文缩进与色带内边距统一按 4 列扣除。
export const MERMAID_GUTTER_COLS = 4;

interface FenceOpening {
  char: string;
  len: number;
  info: string;
}

interface OpenFence {
  char: string;
  len: number;
  isMermaid: boolean;
  start: number;
  contentStart: number;
  mermaid: MermaidSegment | null;
}

function fenceOpening(line: string): FenceOpening | null {
  let index = 0;
  let columns = 0;
  while (index < line.length && (line[index] === " " || line[index] === "\t")) {
    columns += line[index] === "\t" ? 4 : 1;
    index += 1;
    if (columns > 3) return null;
  }
  const match = /^(`{3,}|~{3,})(.*)$/.exec(line.slice(index));
  if (!match) return null;
  return {
    char: match[1][0],
    len: match[1].length,
    info: match[2].trim(),
  };
}

function decodeMermaidEntities(source: string): string {
  return source
    .replace(/&#x([0-9a-f]+);/gi, (_, hex: string) =>
      String.fromCodePoint(Number.parseInt(hex, 16)),
    )
    .replace(/&#(\d+);/g, (_, dec: string) =>
      String.fromCodePoint(Number.parseInt(dec, 10)),
    )
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

function trimMarkdownBoundaries(raw: string): string {
  return raw
    .replace(/^(?:[ \t]*\r?\n)+/, "")
    .replace(/(?:\r?\n[ \t]*)+$/, "");
}

export function segmentAssistantMarkdown(
  itemId: string,
  text: string,
): AssistantSegment[] {
  const segments: AssistantSegment[] = [];
  if (text.length === 0) return segments;

  let mdStart: number | null = null;
  let fence: OpenFence | null = null;
  let segmentOrdinal = 0;
  let mermaidOrdinal = 0;
  let offset = 0;

  const pushMarkdown = (end: number, atEnd: boolean) => {
    if (mdStart === null) return;
    const raw = text.slice(mdStart, end);
    mdStart = null;
    const trimmed = trimMarkdownBoundaries(raw);
    if (trimmed.length === 0) return;
    segments.push({
      kind: "markdown",
      id: `${itemId}:seg:${segmentOrdinal}`,
      ordinal: segmentOrdinal,
      text: trimmed,
      atEnd,
    });
    segmentOrdinal += 1;
  };

  for (const raw of text.split("\n")) {
    const lineStart = offset;
    const lineEnd = offset + raw.length;
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const opening = fenceOpening(line);

    if (fence === null) {
      if (opening) {
        const language = opening.info.split(/\s+/)[0].toLowerCase();
        const isMermaid = language === "mermaid";
        if (isMermaid) {
          pushMarkdown(lineStart, false);
          const mermaid: MermaidSegment = {
            kind: "mermaid",
            id: `${itemId}:seg:${segmentOrdinal}`,
            ordinal: segmentOrdinal,
            mermaidOrdinal,
            source: "",
            open: true,
            start: lineStart,
            end: lineEnd,
          };
          segmentOrdinal += 1;
          mermaidOrdinal += 1;
          segments.push(mermaid);
          fence = {
            char: opening.char,
            len: opening.len,
            isMermaid: true,
            start: lineStart,
            contentStart: lineEnd + 1,
            mermaid,
          };
        } else {
          if (mdStart === null) mdStart = lineStart;
          fence = {
            char: opening.char,
            len: opening.len,
            isMermaid: false,
            start: lineStart,
            contentStart: lineEnd + 1,
            mermaid: null,
          };
        }
      } else if (mdStart === null) {
        mdStart = lineStart;
      }
    } else if (
      opening &&
      opening.char === fence.char &&
      opening.len >= fence.len &&
      opening.info.length === 0
    ) {
      if (fence.isMermaid && fence.mermaid) {
        fence.mermaid.source = decodeMermaidEntities(
          text.slice(fence.contentStart, lineStart).trimEnd(),
        );
        fence.mermaid.open = false;
        fence.mermaid.end = lineEnd;
      }
      fence = null;
    }

    offset = lineEnd + 1;
  }

  if (fence?.isMermaid && fence.mermaid) {
    fence.mermaid.source = decodeMermaidEntities(
      text.slice(fence.contentStart).trimEnd(),
    );
    fence.mermaid.open = true;
    fence.mermaid.end = text.length;
  }
  pushMarkdown(text.length, true);
  return segments;
}

export function mermaidSourceHash(source: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < source.length; index += 1) {
    hash ^= source.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193);
  }
  return `${(hash >>> 0).toString(16).padStart(8, "0")}-${source.length}`;
}

export function mermaidUiKey(source: string, ordinal: number): string {
  return `${mermaidSourceHash(source)}:${ordinal}`;
}

export function mermaidOpenKey(itemId: string, ordinal: number): string {
  return `open:${itemId}:${ordinal}`;
}

export function mermaidBlockUiKey(segment: MermaidSegment, itemId: string): string {
  return segment.open
    ? mermaidOpenKey(itemId, segment.mermaidOrdinal)
    : mermaidUiKey(segment.source, segment.mermaidOrdinal);
}

export function mermaidBaseKey(
  source: string,
  channel: MermaidChannel,
  open = false,
): string {
  return `${mermaidSourceHash(source)}:${channel}${open ? ":open" : ""}`;
}

export function mermaidRenderKey(
  source: string,
  width: number,
  channel: MermaidChannel,
  open = false,
): string {
  const hash = mermaidSourceHash(source);
  if (channel === "svg") return `${hash}:svg${open ? ":open" : ""}`;
  return `${hash}:ascii:${Math.max(1, Math.floor(width))}${open ? ":open" : ""}`;
}

export function mermaidAvailableCols(input: MermaidLayoutInput): number {
  let cols = Number.isFinite(input.viewportCols) ? Math.floor(input.viewportCols) : 20;
  if (input.docksVisible) {
    if (input.leftOpen) cols -= input.leftWidth;
    if (input.rightOpen) cols -= input.rightWidth;
  }
  return Math.max(20, cols - MERMAID_GUTTER_COLS);
}
