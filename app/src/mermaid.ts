// ~keep
// 统一 Mermaid 本地同步渲染封装：TUI 走 lovely-mermaid 并按可用列宽校验，Web/GUI 走 pele SVG 并内联 --pele-* 明暗主题变量。

import { token } from "nsh";
import { render as renderLovelyMermaid } from "./vendor/lovely-mermaid";
import { render as renderPele } from "./vendor/pele";
import type { MermaidChannel } from "./mermaidDocument";

export interface MermaidEngineOutput {
  lines: string[] | null;
  svg: string | null;
}

export interface MermaidRenderOptions {
  // ~keep
  /** 未闭合围栏：保留上一有效帧并裁去 Web 端末尾不完整行。 */
  open?: boolean;
  // ~keep
  /** 内联到 <svg style> 的主题变量；缺省读取当前 appearance 的语义 token。 */
  themeVars?: string;
}

// ~keep --pele-* 与 app/theme.json 语义 token 的唯一映射：颜色值全部经 nsh token() 读取当前明暗外观。
export const PELE_THEME_TOKEN_MAP: ReadonlyArray<readonly [string, string]> = [
  ["--pele-bg", "background"],
  ["--pele-fg", "foreground"],
  ["--pele-muted", "muted-foreground"],
  ["--pele-line", "foreground"],
  ["--pele-surface", "card"],
  ["--pele-surface-alt", "surface-code"],
  ["--pele-border", "border"],
  ["--pele-accent", "primary"],
  ["--pele-error", "destructive"],
  ["--pele-critical", "destructive"],
  ["--pele-fg-on-dark", "primary-foreground"],
  ["--pele-fg-on-light", "foreground"],
  ["--pele-series-1", "chart-1"],
  ["--pele-series-2", "chart-2"],
  ["--pele-series-3", "chart-3"],
  ["--pele-series-4", "chart-4"],
  ["--pele-series-5", "chart-5"],
  ["--pele-series-6", "chart-1"],
  ["--pele-series-7", "chart-2"],
  ["--pele-series-8", "chart-3"],
] as const;

const PELE_THEME_FONTS =
  "--pele-font:Cabin, sans-serif;--pele-font-mono:'Fragment Mono', monospace;";

function cssTokenValue(name: string): string {
  const value = token(name as never) as string | number;
  if (typeof value === "number") return `${value}px`;
  return String(value);
}

export function peleThemeVars(): string {
  const mapped = PELE_THEME_TOKEN_MAP.map(
    ([cssVar, tokenName]) => `${cssVar}:${cssTokenValue(tokenName)};`,
  ).join("");
  const radius = cssTokenValue("radius");
  return `${mapped}${PELE_THEME_FONTS}--pele-radius:${radius};`;
}

// ~keep
// nsh SVG 位图器不解析 CSS 自定义属性：保留 --pele-* 声明同时把 var(...) 引用展开为当前明暗具体值。
// 仅展开 <style> 与标签属性，绝不改写 <text> 等文本节点正文；fallback 允许括号嵌套。
const XML_ATTRIBUTE_ESCAPES: Readonly<Record<string, string>> = {
  "&": "&amp;",
  '"': "&quot;",
  "<": "&lt;",
  ">": "&gt;",
};

function escapeXmlAttribute(value: string): string {
  return value.replace(/[&"<>]/g, (char) => XML_ATTRIBUTE_ESCAPES[char] ?? char);
}

function findClosingParen(text: string, openIndex: number): number {
  let depth = 0;
  for (let index = openIndex; index < text.length; index += 1) {
    const char = text[index];
    if (char === "(") depth += 1;
    else if (char === ")") {
      depth -= 1;
      if (depth === 0) return index;
    }
  }
  return -1;
}

function splitVarArguments(inner: string): { name: string; fallback: string | null } | null {
  let depth = 0;
  let comma = -1;
  for (let index = 0; index < inner.length; index += 1) {
    const char = inner[index];
    if (char === "(") depth += 1;
    else if (char === ")") depth = Math.max(0, depth - 1);
    else if (char === "," && depth === 0) {
      comma = index;
      break;
    }
  }
  const name = (comma < 0 ? inner : inner.slice(0, comma)).trim();
  if (!/^--[A-Za-z0-9_-]+$/.test(name)) return null;
  return { name, fallback: comma < 0 ? null : inner.slice(comma + 1).trim() };
}

function resolveVarReferences(
  text: string,
  raw: Readonly<Record<string, string>>,
  options: { depth?: number; escape?: boolean } = {},
): string {
  const depth = options.depth ?? 0;
  const escape = options.escape === true;
  let output = "";
  let cursor = 0;
  while (cursor < text.length) {
    const start = text.indexOf("var(", cursor);
    if (start < 0) {
      output += text.slice(cursor);
      break;
    }
    output += text.slice(cursor, start);
    const end = findClosingParen(text, start + 3);
    if (end < 0) {
      output += text.slice(start);
      break;
    }
    const original = text.slice(start, end + 1);
    const args = splitVarArguments(text.slice(start + 4, end));
    let value = original;
    if (args) {
      const mapped = raw[args.name];
      if (mapped !== undefined) {
        value =
          depth < 4
            ? resolveVarReferences(mapped, raw, { depth: depth + 1 })
            : mapped;
      } else if (args.fallback !== null) {
        value = resolveVarReferences(args.fallback, raw, { depth: depth + 1 });
      }
    }
    output += escape ? escapeXmlAttribute(value) : value;
    cursor = end + 1;
  }
  return output;
}

function findTagEnd(text: string, start: number): number {
  let quote: string | null = null;
  for (let index = start + 1; index < text.length; index += 1) {
    const char = text[index];
    if (quote !== null) {
      if (char === quote) quote = null;
    } else if (char === '"' || char === "'") {
      quote = char;
    } else if (char === ">") {
      return index;
    }
  }
  return -1;
}

function resolveSvgVarReferences(
  svg: string,
  raw: Readonly<Record<string, string>>,
): string {
  const lower = svg.toLowerCase();
  let output = "";
  let cursor = 0;
  while (cursor < svg.length) {
    const tagStart = svg.indexOf("<", cursor);
    if (tagStart < 0) {
      output += svg.slice(cursor);
      break;
    }
    output += svg.slice(cursor, tagStart);
    if (svg.startsWith("<!--", tagStart)) {
      const commentEnd = svg.indexOf("-->", tagStart + 4);
      if (commentEnd < 0) {
        output += svg.slice(tagStart);
        break;
      }
      output += svg.slice(tagStart, commentEnd + 3);
      cursor = commentEnd + 3;
      continue;
    }
    if (svg.startsWith("<![CDATA[", tagStart)) {
      const cdataEnd = svg.indexOf("]]>", tagStart + 9);
      if (cdataEnd < 0) {
        output += svg.slice(tagStart);
        break;
      }
      output += svg.slice(tagStart, cdataEnd + 3);
      cursor = cdataEnd + 3;
      continue;
    }
    const tagEnd = findTagEnd(svg, tagStart);
    if (tagEnd < 0) {
      output += svg.slice(tagStart);
      break;
    }
    const tagText = svg.slice(tagStart, tagEnd + 1);
    const tagName = /^<\s*([A-Za-z][A-Za-z0-9:_-]*)/.exec(tagText)?.[1]?.toLowerCase() ?? "";
    if (tagName === "style" && !tagText.startsWith("</")) {
      const closeStart = lower.indexOf("</style", tagEnd + 1);
      if (closeStart >= 0) {
        const closeEnd = findTagEnd(svg, closeStart);
        if (closeEnd >= 0) {
          output += resolveVarReferences(tagText, raw, { escape: true });
          output += resolveVarReferences(svg.slice(tagEnd + 1, closeStart), raw);
          output += svg.slice(closeStart, closeEnd + 1);
          cursor = closeEnd + 1;
          continue;
        }
      }
    }
    output += resolveVarReferences(tagText, raw, { escape: true });
    cursor = tagEnd + 1;
  }
  return output;
}

// ~keep
/** 将主题变量合并进 pele 根 <svg> 的 style，保证 data URI 图片脱离页面 CSS 后仍随明暗主题着色。 */
export function injectPeleTheme(svg: string, vars: string = peleThemeVars()): string {
  if (!svg.startsWith("<svg")) return svg;
  const openEnd = svg.indexOf(">");
  if (openEnd < 0) return svg;
  const openTag = svg.slice(0, openEnd);
  const raw: Record<string, string> = {};
  const collectDeclarations = (styleText: string) => {
    for (const declaration of styleText.split(";")) {
      const colon = declaration.indexOf(":");
      if (colon <= 0) continue;
      const name = declaration.slice(0, colon).trim();
      if (name.startsWith("--")) raw[name] = declaration.slice(colon + 1).trim();
    }
  };
  collectDeclarations(vars);
  const existingStyle = /\sstyle="([^"]*)"/.exec(openTag);
  if (existingStyle) collectDeclarations(existingStyle[1]);
  const escapedVars = escapeXmlAttribute(vars);
  const themedOpenTag = existingStyle
    ? openTag.replace(/\sstyle="/, () => ` style="${escapedVars}`)
    : `${openTag} style="${escapedVars}"`;
  return resolveSvgVarReferences(`${themedOpenTag}${svg.slice(openEnd)}`, raw);
}

// ~keep
/** 未闭合围栏的统一切片器：TUI 保留原流式前缀，Web/GUI 裁去末尾不完整行后再交给 pele。 */
export function sliceMermaidStreamSource(
  source: string,
  channel: MermaidChannel,
  open: boolean,
): string {
  if (!open || channel === "ascii" || source.length === 0) return source;
  if (source.endsWith("\n")) return source;
  const lastNewline = source.lastIndexOf("\n");
  return lastNewline >= 0 ? source.slice(0, lastNewline) : "";
}

// ~keep
/** 纯本地同步渲染原始结果（SVG 保持未注入主题，便于按当前 appearance 响应式重着色）。 */
export function renderMermaidRaw(
  source: string,
  width: number,
  channel: MermaidChannel,
  open = false,
): MermaidEngineOutput {
  if (channel === "svg") {
    const safeSlice = sliceMermaidStreamSource(source, channel, open);
    if (safeSlice.trim().length === 0) return { lines: null, svg: null };
    try {
      const rendered = renderPele(safeSlice);
      return rendered.svg.length > 0
        ? { lines: null, svg: rendered.svg }
        : { lines: null, svg: null };
    } catch {
      return { lines: null, svg: null };
    }
  }
  try {
    const art = renderLovelyMermaid(source);
    if (!art || width <= 0 || art.width > width || art.plain.length === 0) {
      return { lines: null, svg: null };
    }
    return { lines: art.plain, svg: null };
  } catch {
    return { lines: null, svg: null };
  }
}

export function renderMermaidSync(
  source: string,
  width: number,
  channel: MermaidChannel,
  options: MermaidRenderOptions = {},
): MermaidEngineOutput {
  const result = renderMermaidRaw(source, width, channel, options.open === true);
  if (channel === "svg" && result.svg) {
    return { lines: null, svg: injectPeleTheme(result.svg, options.themeVars) };
  }
  return result;
}

// ~keep
/** TUI 文本图快捷入口：超宽或无法解析返回 null 走源码回退。 */
export function renderMermaidAscii(source: string, width: number): string[] | null {
  return renderMermaidRaw(source, width, "ascii", false).lines;
}
