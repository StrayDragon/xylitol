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

// ~keep
/** 生成当前 light/dark 外观下可直接内联进 SVG 的 --pele-* 变量声明。 */
export function peleThemeVars(): string {
  const mapped = PELE_THEME_TOKEN_MAP.map(
    ([cssVar, tokenName]) => `${cssVar}:${cssTokenValue(tokenName)};`,
  ).join("");
  const radius = cssTokenValue("radius");
  return `${mapped}${PELE_THEME_FONTS}--pele-radius:${radius};`;
}

// ~keep
/** 将主题变量合并进 pele 根 <svg> 的 style，保证 data URI 图片脱离页面 CSS 后仍随明暗主题着色。 */
export function injectPeleTheme(svg: string, vars: string = peleThemeVars()): string {
  if (!svg.startsWith("<svg")) return svg;
  const openEnd = svg.indexOf(">");
  if (openEnd < 0) return svg;
  const openTag = svg.slice(0, openEnd);
  const themed = / style="/.test(openTag)
    ? openTag.replace(' style="', ` style="${vars}`)
    : `${openTag} style="${vars}"`;
  const combined = `${themed}${svg.slice(openEnd)}`;
  // ~keep nsh SVG 位图器不解析 CSS 自定义属性：保留 --pele-* 声明同时把 var(...) 引用展开为当前明暗具体值。
  const styleMatch = /^<svg[^>]*\sstyle="([^"]*)"/.exec(themed);
  const raw: Record<string, string> = {};
  if (styleMatch) {
    for (const declaration of styleMatch[1].split(";")) {
      const colon = declaration.indexOf(":");
      if (colon <= 0) continue;
      const name = declaration.slice(0, colon).trim();
      if (name.startsWith("--")) raw[name] = declaration.slice(colon + 1).trim();
    }
  }
  const resolveValue = (value: string, depth = 0): string =>
    value.replace(
      /var\((--[A-Za-z0-9_-]+)(?:,([^)]*))?\)/g,
      (match, name: string, fallback: string | undefined) => {
        const mapped = raw[name];
        if (mapped !== undefined) return depth < 4 ? resolveValue(mapped, depth + 1) : mapped;
        if (fallback !== undefined) return resolveValue(fallback, depth + 1);
        return match;
      },
    );
  const resolved: Record<string, string> = {};
  for (const [name, value] of Object.entries(raw)) {
    resolved[name] = resolveValue(value);
  }
  return combined.replace(
    /var\((--[A-Za-z0-9_-]+)(?:,([^)]*))?\)/g,
    (match, name: string, fallback: string | undefined) => {
      if (resolved[name] !== undefined) return resolved[name];
      if (fallback !== undefined) return resolveValue(fallback);
      return match;
    },
  );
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

// ~keep
/** 带当前主题注入的统一同步渲染入口。 */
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
