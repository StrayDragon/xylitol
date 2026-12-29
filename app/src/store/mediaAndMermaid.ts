// ~keep
// Mermaid 渲染缓存纯工具：键值裁剪与 LRU 上限，避免长会话/连续 resize 无限累积渲染结果。

import type { MermaidChannel } from "../mermaidDocument";

export interface MermaidRenderState {
  source: string;
  sourceHash: string;
  width: number;
  channel: MermaidChannel;
  status: "loading" | "ready" | "fallback";
  lines: string[] | null;
  svg: string | null;
}

export const MERMAID_CACHE_LIMIT = 64;

export interface MermaidStreamPeak {
  peakLines: number;
  peakHeightPt: number;
}

// ~keep 流式期间最小保留高度只增不减，闭合后由调用方直接采用精确高度收敛。
export function advanceMermaidPeak(
  current: MermaidStreamPeak,
  lines: number,
  heightPt: number,
): MermaidStreamPeak {
  return {
    peakLines: Math.max(current.peakLines, Number.isFinite(lines) ? lines : 0),
    peakHeightPt: Math.max(
      current.peakHeightPt,
      Number.isFinite(heightPt) ? heightPt : 0,
    ),
  };
}

export function pruneMermaidBlocks<T>(
  blocks: Readonly<Record<string, T>>,
  protectedKeys: Iterable<string>,
  limit: number = MERMAID_CACHE_LIMIT,
): Record<string, T> {
  const keys = Object.keys(blocks);
  if (keys.length <= limit) return { ...blocks };
  const keep = new Set<string>();
  for (const key of protectedKeys) {
    if (Object.prototype.hasOwnProperty.call(blocks, key)) keep.add(key);
  }
  if (keep.size > limit) {
    return Object.fromEntries(
      Array.from(keep)
        .slice(-limit)
        .map((key) => [key, blocks[key]]),
    );
  }
  for (let index = keys.length - 1; index >= 0 && keep.size < limit; index -= 1) {
    const key = keys[index];
    if (key) keep.add(key);
  }
  return Object.fromEntries(
    Array.from(keep)
      .reverse()
      .map((key) => [key, blocks[key]]),
  );
}
