// ~keep
// 压缩展示纯辅助：读取 [[EpochRollup]] 扩展元数据、格式化近似 token 与真实用量，供事件行与 Inspect 共用。

import type {
  CompactionTokenUsage,
  EpochRollup,
  FinishReason,
} from "./protocol";

export const COMPACTION_EXTENSION_KEY = "xylitol.compaction";

export interface CompactionMetadata {
  plugin_id?: string;
  plugin_version?: string;
  policy_id?: string;
  config_hash?: string;
  prefix_hash?: string;
  prefix_preserved?: boolean;
  trigger?: string;
  tool_policy?: CompactionToolPolicy;
  tool_calls_requested?: number;
  tool_calls_denied?: number;
  tool_calls_executed?: number;
  tool_rounds?: number;
  review_retries?: number;
  model_id?: string;
  summary_model_id?: string;
  source_model_id?: string;
  tokens_before?: number;
  tokens_after?: number;
  tokens_approximate?: boolean;
  ratio?: number;
  retained_user_turns?: number;
  summary_preview?: string;
  summary_truncated?: boolean;
  usage?: CompactionTokenUsage;
  usage_exact?: boolean;
  audit_cas_ref?: string | null;
}

export interface CompactionToolPolicy {
  mode?: string;
  wire_names?: string[];
}

export interface CompactionToolDecision {
  round?: number;
  tool_call_id?: string;
  wire_name?: string;
  side_effect?: string;
  decision?: string;
  code?: string | null;
  error?: string | null;
}

export interface CompactionAuditReview {
  decision?: string;
  detail?: string | null;
}

export interface CompactionAuditRound {
  round?: number;
  request_max_output_tokens?: number | null;
  response?: CompactionAuditResponse;
  tool_decisions?: CompactionToolDecision[];
  review?: CompactionAuditReview | null;
}

export interface CompactionAuditMessage {
  role?: string;
  content?: string;
  tool_calls?: unknown[];
  wire_name?: string;
  is_error?: boolean;
  label?: string;
  body?: string;
}

export interface CompactionAuditRequest {
  fingerprint?: { model_id?: string; manifest?: Record<string, unknown> };
  system_blocks?: string[];
  messages?: CompactionAuditMessage[];
  tools?: unknown[];
  max_output_tokens?: number | null;
  temperature?: number | null;
  immutable_prefix_messages?: number | null;
}

export interface CompactionAuditResponse {
  model_id?: string;
  provider_id?: string;
  assistant_text?: string;
  reasoning?: string | null;
  tool_calls?: number;
  usage?: CompactionTokenUsage;
  finish_reason?: FinishReason | string;
}

export interface CompactionAudit {
  plugin_id?: string;
  plugin_version?: string;
  config_hash?: string;
  prefix_hash?: string;
  prefix_preserved?: boolean;
  trigger?: string;
  tool_policy?: CompactionToolPolicy;
  model_id?: string;
  source_model_id?: string;
  provider_id?: string;
  source_thread_id?: string;
  source_epoch_id?: string;
  source_seq_start?: number;
  source_seq_end?: number;
  retained_user_turns?: number;
  instructions?: string | null;
  request?: CompactionAuditRequest;
  response?: CompactionAuditResponse;
  rounds?: CompactionAuditRound[];
  total_usage?: CompactionTokenUsage;
  tool_calls_requested?: number;
  tool_calls_denied?: number;
  tool_calls_executed?: number;
  tool_rounds?: number;
  review_retries?: number;
  tokens_before_estimate?: number;
  tokens_after_estimate?: number;
  approximate_ratio?: number;
  approximate?: boolean;
  shrink_proof?: boolean;
  shrink_proof_applicable?: boolean;
  guarantees?: string[];
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

export function compactionMetadataFromRollup(
  rollup?: EpochRollup | null,
): CompactionMetadata | null {
  const metadata = asRecord(rollup?.extensions?.[COMPACTION_EXTENSION_KEY]);
  return metadata ? (metadata as CompactionMetadata) : null;
}

export function compactionMetadataFromExtensions(
  extensions?: Record<string, unknown> | null,
): CompactionMetadata | null {
  const metadata = asRecord(extensions?.[COMPACTION_EXTENSION_KEY]);
  return metadata ? (metadata as CompactionMetadata) : null;
}

export function formatApproxTokens(value: number | undefined): string {
  if (typeof value !== "number" || !Number.isFinite(value)) return "约 —";
  return `约 ${Math.round(value).toLocaleString("en-US")}`;
}

export function formatExactTokens(value: number | undefined): string {
  if (typeof value !== "number" || !Number.isFinite(value)) return "—";
  return Math.round(value).toLocaleString("en-US");
}

export function formatCompactionRatio(ratio: number | undefined): string {
  if (typeof ratio !== "number" || !Number.isFinite(ratio)) return "—";
  const retained = Math.min(100, Math.max(0, Math.round(ratio * 100)));
  return `已缩减 ${100 - retained}%（保留约 ${retained}%）`;
}

export function formatCompactionUsage(usage?: CompactionTokenUsage): string {
  if (!usage) return "";
  const parts = [
    `输入 ${formatExactTokens(usage.input_tokens)}`,
    `输出 ${formatExactTokens(usage.output_tokens)}`,
  ];
  if ((usage.cache_read_tokens ?? 0) > 0) {
    parts.push(`缓存读 ${formatExactTokens(usage.cache_read_tokens)}`);
  }
  return parts.join(" · ");
}

export function compactionSummaryPreview(metadata: CompactionMetadata | null): string {
  return (metadata?.summary_preview ?? "").trim();
}

export function compactionEventSummary(metadata: CompactionMetadata | null): string {
  if (!metadata) return "";
  const parts = [
    `${formatApproxTokens(metadata.tokens_before)} → ${formatApproxTokens(metadata.tokens_after)} tokens`,
    formatCompactionRatio(metadata.ratio),
  ];
  if ((metadata.retained_user_turns ?? 0) > 0) {
    parts.push(`保留最近 ${metadata.retained_user_turns} 个用户轮次`);
  }
  return parts.join(" · ");
}

export function compactionTriggerLabel(trigger?: string): string {
  switch (trigger) {
    case "auto_window":
      return "自动窗口守卫";
    case "manual":
      return "手动 /compact";
    case "model_handoff":
      return "模型切换交接";
    default:
      return trigger ?? "";
  }
}

export function compactionToolPolicyLabel(policy?: CompactionToolPolicy): string {
  if (!policy) return "";
  switch (policy.mode) {
    case "deny_all":
      return "拒绝全部工具";
    case "read_only":
      return "仅允许只读工具";
    case "read_only_allowlist": {
      const names = (policy.wire_names ?? []).filter(Boolean);
      return names.length > 0
        ? `只读白名单：${names.join("、")}`
        : "只读白名单（空）";
    }
    default:
      return policy.mode ?? "";
  }
}

export function compactionToolDecisionLabel(decision: CompactionToolDecision): string {
  const wire = decision.wire_name ?? "tool";
  const round =
    typeof decision.round === "number" ? `第 ${decision.round} 轮` : "压缩轮次";
  switch (decision.decision) {
    case "executed":
      return `${round} · ${wire} · 临时只读执行成功`;
    case "execution_error":
      return `${round} · ${wire} · 临时执行失败${decision.code ? `（${decision.code}）` : ""}`;
    case "denied_by_plugin":
      return `${round} · ${wire} · 策略插件拒绝执行`;
    case "denied_by_runtime":
      return `${round} · ${wire} · 临时工具运行时不可用，已拒绝`;
    default:
      return `${round} · ${wire} · 压缩模式拒绝执行${decision.code ? `（${decision.code}）` : ""}`;
  }
}

export function formatAuditMessage(message: CompactionAuditMessage): string {
  const role = message.role ?? "message";
  const body = message.content ?? message.body ?? "";
  const calls = message.tool_calls?.length ?? 0;
  const error = message.is_error ? " · error" : "";
  const prefix =
    role === "tool_result"
      ? `工具结果${message.wire_name ? ` (${message.wire_name})` : ""}${error}`
      : role === "read_only_historical_fact"
        ? `历史事实${message.label ? ` (${message.label})` : ""}`
        : role;
  return `${prefix}\n${body}${calls > 0 ? `\n工具调用 ${calls} 个` : ""}`;
}
