// ~keep
// MCP 面板 5 态归类单源：把协议 phase 归一为 ready / starting / needs_auth / degraded / failed，供 Dock 与弹层共用。

import type { McpServerStatus } from "../protocol";
import type { SemanticTone } from "../ui";

export type McpPanelState = "ready" | "starting" | "needs_auth" | "degraded" | "failed";

export const MCP_PANEL_STATES: readonly McpPanelState[] = Object.freeze([
  "ready",
  "starting",
  "needs_auth",
  "degraded",
  "failed",
]);

export function classifyMcpState(status: McpServerStatus): McpPanelState {
  if (status.phase === "failed") return "failed";
  if (status.phase === "needs_auth") return "needs_auth";
  if (status.phase === "connecting") return "starting";
  if (status.phase === "disabled") return "degraded";
  if (status.last_error && status.last_error.trim().length > 0) return "degraded";
  return "ready";
}

export const MCP_PANEL_LABEL: Readonly<Record<McpPanelState, string>> = Object.freeze({
  ready: "就绪",
  starting: "启动中",
  needs_auth: "需要授权",
  degraded: "降级",
  failed: "失败",
});

export const MCP_PANEL_TONE: Readonly<Record<McpPanelState, SemanticTone>> = Object.freeze({
  ready: "success",
  starting: "primary",
  needs_auth: "warning",
  degraded: "warning",
  failed: "danger",
});
