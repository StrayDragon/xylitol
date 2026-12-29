// ~keep
// Fact 账本纯归约辅助：工具输出解包、模型切换预检/响应分类与 Surface 列表更新，零 UI 与状态依赖。

import type {
  ModelCatalogView,
  SurfacePayload,
  SwitchModelResponse,
  ThreadStatus,
} from "../protocol";

export interface UnwrappedToolOutput {
  text: string;
  exitCode?: number | null;
  truncated?: boolean;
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
