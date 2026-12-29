// ~keep
// Intl.Segmenter 纯 JS 兜底回归：ZWJ 后遇换行/控制符必须断簇，正常 emoji ZWJ 与 CRLF 仍保持 UAX#29 子集行为。

import { describe, expect, test } from "bun:test";
import { SEGMENTER_FALLBACK } from "./segmenter-fallback";

interface SegmentRow {
  segment: string;
  index: number;
  input: string;
}

function createFallbackSegmenter(): { segment(input: string): Iterable<SegmentRow> } {
  const sandbox: { Intl: { Segmenter?: new () => { segment(input: string): Iterable<SegmentRow> } } } = {
    Intl: {},
  };
  new Function("globalThis", SEGMENTER_FALLBACK)(sandbox);
  if (!sandbox.Intl.Segmenter) throw new Error("fallback Segmenter was not installed");
  return new sandbox.Intl.Segmenter();
}

describe("Intl.Segmenter fallback", () => {
  test("ZWJ 分支不吞并换行、回车等控制符", () => {
    const segmenter = createFallbackSegmenter();
    expect(Array.from(segmenter.segment("a\u200d\nb")).map((row) => row.segment)).toEqual([
      "a\u200d",
      "\n",
      "b",
    ]);
    expect(Array.from(segmenter.segment("a\u200d\r\nb")).map((row) => row.segment)).toEqual([
      "a\u200d",
      "\r\n",
      "b",
    ]);
    expect(Array.from(segmenter.segment("x\u200d\tz")).map((row) => row.segment)).toEqual([
      "x\u200d",
      "\t",
      "z",
    ]);
  });

  test("正常 emoji ZWJ 序列仍保持单簇", () => {
    const segmenter = createFallbackSegmenter();
    expect(Array.from(segmenter.segment("👩\u200d💻")).map((row) => row.segment)).toEqual([
      "👩\u200d💻",
    ]);
  });
});
