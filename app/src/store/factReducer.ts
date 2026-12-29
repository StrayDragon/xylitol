// ~keep
// Fact 账本纯归约辅助：工具输出解包、模型切换预检/响应分类与 Surface 列表更新，零 UI 与状态依赖。

import type {
  CasRef,
  ModelCatalogView,
  SurfacePayload,
  SwitchModelResponse,
  ThreadStatus,
} from "../protocol";

export const TOOL_OUTPUT_WINDOW_MAX_BYTES = 16 * 1024;
export const TOOL_OUTPUT_WINDOW_MAX_LINES = 200;
export const TOOL_OUTPUT_WINDOW_MAX_CHUNKS = 200;
export const TOOL_PREVIEW_MAX_CHARS = 4000;
export const TOOL_PREVIEW_MAX_LINES = 200;

export interface OutputStreamChunk {
  stream: string;
  text: string;
  offsetBytes?: number;
}

export interface UnwrappedToolOutput {
  text: string;
  exitCode?: number | null;
  truncated?: boolean;
  casRef?: CasRef | null;
}

function parseCasRef(value: unknown): CasRef | null {
  if (!value || typeof value !== "object") return null;
  const ref = value as Record<string, unknown>;
  if (
    typeof ref.blake3 !== "string" ||
    typeof ref.byte_len !== "number" ||
    typeof ref.preview !== "string" ||
    typeof ref.content_type !== "string"
  ) {
    return null;
  }
  return {
    blake3: ref.blake3,
    byte_len: ref.byte_len,
    preview: ref.preview,
    content_type: ref.content_type,
    truncated: typeof ref.truncated === "boolean" ? ref.truncated : false,
  };
}

function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        index += 1;
      } else {
        bytes += 3;
      }
    } else bytes += 3;
  }
  return bytes;
}

// ~keep 工具输出只保留尾部滚动窗口，避免逐块全量拼接导致内存与渲染 O(N^2) 膨胀。
export function boundToolOutputWindow(
  text: string,
  maxBytes = TOOL_OUTPUT_WINDOW_MAX_BYTES,
  maxLines = TOOL_OUTPUT_WINDOW_MAX_LINES,
): string {
  if (!text) return "";
  let result = text;
  let newlines = 0;
  let lineStart = 0;
  for (let index = result.length - 1; index >= 0; index -= 1) {
    if (result.charCodeAt(index) === 10) {
      newlines += 1;
      if (newlines >= maxLines) {
        lineStart = index + 1;
        break;
      }
    }
  }
  if (lineStart > 0) result = result.slice(lineStart);
  let bytes = 0;
  let byteStart = result.length;
  for (let index = result.length - 1; index >= 0; ) {
    const code = result.charCodeAt(index);
    let size = 1;
    let step = 1;
    if (code >= 0xdc00 && code <= 0xdfff && index > 0) {
      const prev = result.charCodeAt(index - 1);
      if (prev >= 0xd800 && prev <= 0xdbff) {
        size = 4;
        step = 2;
      } else {
        size = 3;
      }
    } else if (code >= 0x800) {
      size = 3;
    } else if (code >= 0x80) {
      size = 2;
    }
    if (bytes + size > maxBytes) break;
    bytes += size;
    index -= step;
    byteStart = index + 1;
  }
  return result.slice(byteStart);
}

function chunkLineCount(text: string): number {
  if (!text) return 0;
  let lines = 1;
  for (let index = 0; index < text.length; index += 1) {
    if (text.charCodeAt(index) === 10) lines += 1;
  }
  return lines;
}

// ~keep 输出块列表与 outputText 使用同一窗口预算；超窗时从最旧块开始淘汰，单块过大时取其尾部窗口。
export function boundOutputStreamChunks(
  chunks: OutputStreamChunk[],
  maxBytes = TOOL_OUTPUT_WINDOW_MAX_BYTES,
  maxLines = TOOL_OUTPUT_WINDOW_MAX_LINES,
  maxChunks = TOOL_OUTPUT_WINDOW_MAX_CHUNKS,
): OutputStreamChunk[] {
  if (chunks.length === 0) return chunks;
  let totalBytes = 0;
  let totalLines = 0;
  for (const chunk of chunks) {
    totalBytes += utf8ByteLength(chunk.text);
    totalLines += chunkLineCount(chunk.text);
  }
  let start = 0;
  while (
    start < chunks.length - 1 &&
    (totalBytes > maxBytes ||
      totalLines > maxLines ||
      chunks.length - start > maxChunks)
  ) {
    const removed = chunks[start];
    totalBytes -= utf8ByteLength(removed.text);
    totalLines -= chunkLineCount(removed.text);
    start += 1;
  }
  const result = start > 0 ? chunks.slice(start) : chunks.slice();
  if (result.length === 0) return result;
  if (start === chunks.length - 1) {
    const last = result[0];
    const bounded = boundToolOutputWindow(last.text, maxBytes, maxLines);
    if (bounded.length !== last.text.length) {
      result[0] = { ...last, text: bounded };
    }
  }
  return result;
}

export function appendBoundedOutputStreamChunk(
  previous: OutputStreamChunk[],
  stream: string,
  chunk: string,
  offsetBytes?: number,
): OutputStreamChunk[] {
  const last = previous[previous.length - 1];
  const firstOffset = offsetBytes ?? last?.offsetBytes;
  const next =
    last && last.stream === stream
      ? [
          ...previous.slice(0, -1),
          {
            stream: last.stream,
            text: last.text + chunk,
            offsetBytes: last.offsetBytes ?? firstOffset,
          },
        ]
      : [...previous, { stream, text: chunk, offsetBytes: firstOffset }];
  return boundOutputStreamChunks(next);
}

// ~keep 宿主工具结果在 inline 载荷中可能保留 JSON 信封；实时、回放与 Web 统一经此解包。
export function unwrapToolOutput(raw: string): UnwrappedToolOutput {
  const trimmed = raw.trim();
  if (
    trimmed.startsWith("{") &&
    trimmed.endsWith("}") &&
    trimmed.includes('"output"')
  ) {
    try {
      const parsed = JSON.parse(trimmed) as Record<string, unknown>;
      if (
        parsed &&
        typeof parsed.output === "string" &&
        ("exit_code" in parsed || "truncated" in parsed || "duration_ms" in parsed)
      ) {
        return {
          text: parsed.output,
          exitCode:
            typeof parsed.exit_code === "number" ? parsed.exit_code : null,
          truncated: typeof parsed.truncated === "boolean" ? parsed.truncated : undefined,
          casRef: parseCasRef(parsed.cas_ref),
        };
      }
    } catch {
      // ~keep 非 JSON 或截断信封按原始文本展示，避免吞掉模型真实输出。
    }
  }
  return { text: raw };
}

export type ModelSwitchState = "in_place" | "handoff" | "queued";

export interface ReasoningEffortValidation {
  ok: boolean;
  value?: string;
  error?: string;
}

export interface ModelSwitchPreflightInput {
  threadStatus: ThreadStatus;
  targetModel?: Pick<ModelCatalogView, "matches_active_tool_manifest"> | null;
  recommendedMode?: string | null;
}

export function validateReasoningEffort(
  effort: string | undefined,
  levels: readonly string[],
): ReasoningEffortValidation {
  if (effort === undefined) {
    return { ok: true, value: undefined };
  }
  if (effort === "") {
    return { ok: true, value: "" };
  }
  if (levels.includes(effort)) {
    return { ok: true, value: effort };
  }
  return {
    ok: false,
    error: `reasoning_effort \`${effort}\` 不在可选档位 [${levels.join(", ")}] 内`,
  };
}

export function preflightModelSwitch(input: ModelSwitchPreflightInput): ModelSwitchState {
  if (input.threadStatus !== "idle") {
    return "queued";
  }
  if (
    input.recommendedMode === "handoff" ||
    input.targetModel?.matches_active_tool_manifest === false
  ) {
    return "handoff";
  }
  return "in_place";
}

export function classifySwitchResponse(response: SwitchModelResponse): ModelSwitchState {
  if (response.effective_at === "next_turn") return "queued";
  if (!response.dry_run && !response.applied_immediately) return "queued";
  if (response.recommended_mode === "handoff" || response.resolved_mode === "handoff") {
    return "handoff";
  }
  return "in_place";
}

export function upsertSurface(list: SurfacePayload[], next: SurfacePayload): SurfacePayload[] {
  const filtered = list.filter((surface) => surface.surface_id !== next.surface_id);
  return [...filtered, next];
}
