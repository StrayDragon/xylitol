// ~keep
// Inspect 纯数据派生辅助：轨迹节点标签/过滤、指标摘要、CAS 载荷条目与节点 diff 投影，零 UI 组件依赖。

import type { TreeItem } from "../../ui";
import type { CasRef } from "../../protocol";
import { compareTraceNodes, type TraceNode } from "../../selectors";

export interface TraceMetrics {
  modelId: string | null;
  effort: string | null;
  durationMs: number | null;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  costMicros: number;
}

export interface TraceDiffModel {
  title: string;
  language: string;
  oldValue: string;
  newValue: string;
}

export interface PayloadEntry {
  key: string;
  nodeId: string;
  kind: "request" | "wire";
  casRef: CasRef;
  nodeLabel: string;
  label: string;
}

export function traceNodeLabel(node: TraceNode): string {
  switch (node.kind) {
    case "thread":
      return node.label || "线程";
    case "epoch":
      return node.label;
    case "turn": {
      const status =
        node.status === "running"
          ? " · 运行中"
          : node.status === "completed"
            ? " · 已完成"
            : node.status === "cancelled"
              ? " · 已取消"
              : node.status === "budget_exhausted"
                ? " · 预算熔断"
                : " · 待执行";
      return `${node.label}${status}`;
    }
    case "step":
      return node.label;
    case "llm_call": {
      const model = node.modelId ? ` ${node.modelId}` : "";
      const duration = node.debugTrace?.duration_ms;
      const suffix =
        typeof duration === "number" ? ` · ${formatDuration(duration)}` : "";
      return `LLM${model}${suffix}`;
    }
    case "tool_call": {
      const status =
        node.status === "completed"
          ? " · 完成"
          : node.status === "aborted"
            ? " · 中止"
            : node.status === "running"
              ? " · 运行中"
              : " · 计划";
      return `${node.label}${status}`;
    }
    case "decision":
      return `${node.label}${node.status === "pending" ? " · 待审批" : " · 已处理"}`;
    default:
      return (node as { label?: string }).label ?? "节点";
  }
}

export function flattenTraceNodes(root: TraceNode): TraceNode[] {
  const rows: TraceNode[] = [];
  const walk = (node: TraceNode) => {
    rows.push(node);
    for (const child of node.children) walk(child);
  };
  walk(root);
  return rows;
}

export function collectFolderIds(root: TraceNode): string[] {
  const ids: string[] = [];
  const walk = (node: TraceNode) => {
    if (node.children.length > 0) {
      ids.push(node.id);
      for (const child of node.children) walk(child);
    }
  };
  walk(root);
  return ids;
}

export function filterTraceTree(root: TraceNode, query: string): TreeItem[] {
  if (root.children.length === 0) return [];
  const needle = query.trim().toLowerCase();
  const walk = (node: TraceNode): TreeItem | null => {
    const label = traceNodeLabel(node);
    const children = node.children
      .map(walk)
      .filter((item): item is TreeItem => item !== null);
    if (
      needle.length > 0 &&
      !label.toLowerCase().includes(needle) &&
      children.length === 0
    ) {
      return null;
    }
    return {
      id: node.id,
      label,
      children: children.length > 0 ? children : undefined,
    };
  };
  const rootItem = walk(root);
  return rootItem ? [rootItem] : [];
}

export function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0ms";
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)}s`;
  return `${Math.round(ms)}ms`;
}

export function formatCost(micros: number): string {
  return `$${(micros / 1_000_000).toFixed(2)}`;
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
    } else bytes += 3;
  }
  return bytes;
}

export function formatByteSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${Math.round(bytes)} B`;
}

function effortOf(node: TraceNode): string | null {
  if (node.kind === "llm_call") {
    const debug = node.debugTrace as Record<string, unknown> | null | undefined;
    const effort = debug?.reasoning_effort;
    if (typeof effort === "string" && effort.trim().length > 0) return effort;
  }
  for (const child of node.children) {
    const found = effortOf(child);
    if (found) return found;
  }
  return null;
}

export function traceMetrics(node: TraceNode): TraceMetrics {
  const summary = compareTraceNodes(null, node).summary;
  const usage = summary.tokenDelta;
  return {
    modelId: summary.rightModelId,
    effort: effortOf(node),
    durationMs: summary.rightDurationMs,
    inputTokens: usage.input_tokens,
    outputTokens: usage.output_tokens,
    cacheReadTokens: usage.cache_read_tokens,
    cacheWriteTokens: usage.cache_write_tokens,
    costMicros: usage.cost_micros,
  };
}

export function cacheHitPercent(metrics: TraceMetrics): number {
  if (metrics.inputTokens <= 0) return 0;
  return Math.min(
    100,
    Math.round((metrics.cacheReadTokens / metrics.inputTokens) * 100),
  );
}

function guessLanguage(text: string): string {
  const trimmed = text.trimStart();
  if (trimmed.startsWith("{") || trimmed.startsWith("[")) return "json";
  return "text";
}

function comparableValue(node: TraceNode): unknown {
  return JSON.parse(
    JSON.stringify(node, (key, value) => {
      if (
        key === "id" ||
        key === "label" ||
        key === "factSeqs" ||
        key === "correlationId" ||
        key === "children"
      ) {
        return undefined;
      }
      return value;
    }),
  ) as unknown;
}

export function comparableJson(node: TraceNode): string {
  return JSON.stringify(comparableValue(node), null, 2);
}

export function traceDiffModel(node: TraceNode): TraceDiffModel {
  switch (node.kind) {
    case "tool_call": {
      const source = `${node.argumentsText ?? ""}\n${node.outputText ?? ""}`;
      return {
        title: node.wireName ?? node.label,
        language: guessLanguage(source),
        oldValue: node.argumentsText ?? "",
        newValue: node.outputText ?? "",
      };
    }
    case "llm_call":
      return {
        title: node.modelId ?? node.label,
        language: "markdown",
        oldValue: node.reasoning ?? "",
        newValue: node.assistantText ?? "",
      };
    case "decision":
      return {
        title: node.label,
        language: "json",
        oldValue: JSON.stringify(node.summary ?? {}, null, 2),
        newValue:
          node.outcome === undefined ? "" : JSON.stringify(node.outcome, null, 2),
      };
    default:
      return {
        title: traceNodeLabel(node),
        language: "json",
        oldValue: "",
        newValue: comparableJson(node),
      };
  }
}

export function collectToolNames(node: TraceNode): string[] {
  const names: string[] = [];
  const walk = (current: TraceNode) => {
    if (current.kind === "tool_call") {
      names.push(current.wireName ?? current.label);
    }
    for (const child of current.children) walk(child);
  };
  walk(node);
  return names;
}

export function collectPayloadEntries(root: TraceNode): PayloadEntry[] {
  const entries: PayloadEntry[] = [];
  const push = (
    node: TraceNode,
    kind: "request" | "wire",
    casRef: CasRef,
  ) => {
    const nodeLabel = traceNodeLabel(node);
    const prefix = kind === "wire" ? "wire_request_cas" : "request_cas";
    const preview = casRef.preview.trim().slice(0, 32);
    const key = `${node.id}:${kind}`;
    const parts = [prefix, nodeLabel, formatByteSize(casRef.byte_len)];
    if (preview.length > 0) parts.push(preview);
    entries.push({
      key,
      nodeId: node.id,
      kind,
      casRef,
      nodeLabel,
      label: parts.join(" · "),
    });
  };
  const walk = (node: TraceNode) => {
    if (node.kind === "llm_call") {
      if (node.requestCasRef) push(node, "request", node.requestCasRef);
      if (node.wireRequestCasRef) push(node, "wire", node.wireRequestCasRef);
    }
    for (const child of node.children) walk(child);
  };
  if (root.children.length > 0) walk(root);
  return entries;
}
