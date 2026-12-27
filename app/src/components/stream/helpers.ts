// ~keep
// 对话流 6 原子模块共用的纯展示工具：时间、耗时、字节、模态判定与安全参数解析，零 UI 依赖。

import type { CasRef } from "../../protocol";

export function formatClockTime(ms?: number): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return "";
  const date = new Date(ms);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatDuration(ms?: number): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
  return `${Math.round(ms)}ms`;
}

export function formatElapsed(ms?: number): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "0.0s";
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

export function utf8ByteLength(value: string): number {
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
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

export type MediaModality = "image" | "pdf" | "audio" | "video" | "file";

export function modalityOf(contentType: string): MediaModality {
  const lower = (contentType || "").toLowerCase();
  if (lower.startsWith("image/")) return "image";
  if (lower === "application/pdf" || lower.endsWith("/pdf")) return "pdf";
  if (lower.startsWith("audio/")) return "audio";
  if (lower.startsWith("video/")) return "video";
  return "file";
}

export const MODALITY_LABEL: Readonly<Record<MediaModality, string>> = Object.freeze({
  image: "图像",
  pdf: "PDF",
  audio: "音频",
  video: "视频",
  file: "文件",
});

export function attachmentSrc(casRef: CasRef): string {
  const preview = (casRef.preview ?? "").trim();
  if (
    preview.startsWith("data:") ||
    preview.startsWith("http://") ||
    preview.startsWith("https://") ||
    preview.startsWith("asset:")
  ) {
    return preview;
  }
  return `cas://${casRef.blake3}`;
}

export function shortHash(blake3: string): string {
  return (blake3 ?? "").slice(0, 6);
}

export function lineCount(text: string): number {
  if (!text) return 0;
  return text.split("\n").length;
}

export function parseObject(raw?: string): Record<string, unknown> | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed = JSON.parse(trimmed) as unknown;
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

export function stringField(
  source: Record<string, unknown> | null,
  keys: readonly string[],
): string {
  if (!source) return "";
  for (const key of keys) {
    const value = source[key];
    if (typeof value === "string") return value;
  }
  return "";
}

export function finishReasonOf(value: unknown): string | null {
  if (typeof value === "string") return value;
  if (value && typeof value === "object") {
    const reason = (value as { reason?: unknown }).reason;
    if (typeof reason === "string") return reason;
  }
  return null;
}

export function firstLine(text: string, max = 160): string {
  const line = (text ?? "").split("\n").find((entry) => entry.trim().length > 0) ?? "";
  const trimmed = line.trim();
  return trimmed.length > max ? `${trimmed.slice(0, max)}…` : trimmed;
}

export function truncateOutput(text: string, max = 2000): string {
  if (text.length <= max) return text;
  return `${text.slice(0, max)}\n…（其余 ${text.length - max} 字符）`;
}
