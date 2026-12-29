// ~keep
// 无头纯选择器：Trace 树派生、节点比对、决策摘要分区与补全过滤，零 UI / 零像素假设。

import {
  payloadText,
  type CasRef,
  type DebugLlmTraceData,
  type FactEnvelope,
  type FactPayload,
  type ListModelsResponse,
  type ResourceMeter,
  type ThreadStatus,
} from "./protocol";

export type TraceNodeKind =
  | "thread"
  | "epoch"
  | "turn"
  | "step"
  | "llm_call"
  | "tool_call"
  | "decision";

export interface TraceNodeBase {
  kind: TraceNodeKind;
  id: string;
  label: string;
  factSeqs: number[];
  correlationId?: string;
  children: TraceNode[];
}

export interface TraceLlmCall extends TraceNodeBase {
  kind: "llm_call";
  stepIndex?: number;
  attempt?: number;
  epochId?: string;
  modelId?: string | null;
  providerId?: string | null;
  assistantText?: string;
  reasoning?: string;
  usage?: unknown;
  finishReason?: unknown;
  debugTrace?: DebugLlmTraceData | null;
  casRefs?: CasRef[];
  requestCasRef?: CasRef | null;
  wireRequestCasRef?: CasRef | null;
}

export interface TraceToolCall extends TraceNodeBase {
  kind: "tool_call";
  toolCallId: string;
  wireName?: string;
  stepIndex?: number;
  sideEffect?: string;
  status: "planned" | "running" | "completed" | "aborted";
  argumentsText?: string;
  outputText?: string;
  isError?: boolean;
  exitCode?: number | null;
  durationMs?: number;
  reason?: string;
}

export interface TraceDecision extends TraceNodeBase {
  kind: "decision";
  decisionToken: string;
  toolCallId?: string | null;
  requestKind?: string;
  policyHash?: string;
  summary?: Record<string, unknown>;
  status: "pending" | "resolved";
  outcome?: unknown;
  actor?: string | null;
  reason?: string | null;
}

export interface TraceStep extends TraceNodeBase {
  kind: "step";
  stepIndex: number;
  epochId?: string;
  hasMoreWork?: boolean;
  llmCalls: TraceLlmCall[];
  toolCalls: TraceToolCall[];
  decisions: TraceDecision[];
}

export interface TraceTurn extends TraceNodeBase {
  kind: "turn";
  turnIndex: number;
  status: "pending" | "running" | "completed" | "cancelled" | "budget_exhausted";
  userInput?: string;
  totalSteps?: number;
  steps: TraceStep[];
}

export interface TraceEpoch extends TraceNodeBase {
  kind: "epoch";
  epochId: string;
  epochIndex?: number;
  modelId?: string | null;
  status: "active" | "compacted";
  startSeq?: number;
  endSeq?: number;
  strategy?: string;
  tokensBefore?: number;
  tokensAfter?: number;
  turns: TraceTurn[];
}

export interface TraceThread extends TraceNodeBase {
  kind: "thread";
  threadId: string;
  epochs: TraceEpoch[];
}

export type TraceNode =
  | TraceThread
  | TraceEpoch
  | TraceTurn
  | TraceStep
  | TraceLlmCall
  | TraceToolCall
  | TraceDecision;

function touch(node: TraceNodeBase, seq: number): void {
  if (!node.factSeqs.includes(seq)) node.factSeqs.push(seq);
}

function addChild(parent: TraceNodeBase, child: TraceNodeBase): void {
  parent.children.push(child as TraceNode);
}

export function buildTraceTree(facts: readonly FactEnvelope[]): TraceThread {
  const sorted = [...facts].sort((a, b) => a.global_seq - b.global_seq);
  const primaryThreadId = sorted.length > 0 ? sorted[0].thread_id : "";
  const threadFacts = sorted.filter((fact) => fact.thread_id === primaryThreadId);

  const root: TraceThread = {
    kind: "thread",
    id: `thread:${primaryThreadId}`,
    threadId: primaryThreadId,
    label: `Thread ${primaryThreadId}`,
    factSeqs: [],
    children: [],
    epochs: [],
  };

  let currentEpoch: TraceEpoch | null = null;
  let currentTurn: TraceTurn | null = null;
  let currentStep: TraceStep | null = null;
  let turnCounter = 0;
  let implicitEpoch = false;
  const currentStepIndex = (): number => (currentStep ? currentStep.stepIndex : 0);
  const toolNodes = new Map<string, TraceToolCall>();
  const decisionNodes = new Map<string, TraceDecision>();

  const ensureEpoch = (env: FactEnvelope): TraceEpoch => {
    if (currentEpoch) return currentEpoch;
    implicitEpoch = true;
    const epoch: TraceEpoch = {
      kind: "epoch",
      id: `epoch:implicit:${env.thread_id}`,
      epochId: "epoch_implicit",
      label: "上下文段",
      factSeqs: [env.global_seq],
      children: [],
      status: "active",
      turns: [],
    };
    root.epochs.push(epoch);
    addChild(root, epoch);
    currentEpoch = epoch;
    return epoch;
  };

  const ensureTurn = (env: FactEnvelope): TraceTurn => {
    if (
      currentTurn &&
      (currentTurn.status === "pending" ||
        currentTurn.status === "running")
    ) {
      return currentTurn;
    }
    const epoch = ensureEpoch(env);
    const turn: TraceTurn = {
      kind: "turn",
      id: `turn:${turnCounter}`,
      turnIndex: turnCounter,
      label: `Turn ${turnCounter + 1}`,
      factSeqs: [],
      correlationId: env.correlation_id,
      children: [],
      status: "pending",
      steps: [],
    };
    turnCounter += 1;
    epoch.turns.push(turn);
    addChild(epoch, turn);
    currentTurn = turn;
    currentStep = null;
    touch(turn, env.global_seq);
    return turn;
  };

  const ensureStep = (env: FactEnvelope, stepIndex: number, epochId?: string): TraceStep => {
    const turn = ensureTurn(env);
    const existing = turn.steps.find(
      (step) => step.stepIndex === stepIndex && (!epochId || !step.epochId || step.epochId === epochId),
    );
    if (existing) {
      currentStep = existing;
      return existing;
    }
    const step: TraceStep = {
      kind: "step",
      id: `step:${turn.turnIndex}:${stepIndex}`,
      stepIndex,
      epochId,
      label: `Step ${stepIndex + 1}`,
      factSeqs: [],
      correlationId: env.correlation_id,
      children: [],
      llmCalls: [],
      toolCalls: [],
      decisions: [],
    };
    turn.steps.push(step);
    addChild(turn, step);
    currentStep = step;
    return step;
  };

  const createLlmCall = (
    env: FactEnvelope,
    step: TraceStep,
    fields: Partial<TraceLlmCall>,
  ): TraceLlmCall => {
    const node: TraceLlmCall = {
      kind: "llm_call",
      id: `llm:${env.fact_id}`,
      label: fields.modelId ? `LLM ${fields.modelId}` : "LLM call",
      factSeqs: [],
      correlationId: env.correlation_id,
      children: [],
      ...fields,
    };
    step.llmCalls.push(node);
    addChild(step, node);
    return node;
  };

  const attachDebugTrace = (env: FactEnvelope, payload: Extract<FactPayload, { kind: "extension_fact" }>) => {
    const data = payload.data as DebugLlmTraceData;
    const stepIndex = typeof data.step_index === "number" ? data.step_index : currentStep?.stepIndex;
    const epochId = typeof data.epoch_id === "string" ? data.epoch_id : undefined;
    // ~keep 只在当前 Turn 内按 epoch + step 查找调用，绝不跨 Turn 复用同序号或旧 attempt 的节点。
    const turn = currentTurn;
    const candidates =
      turn && stepIndex !== undefined
        ? turn.steps
            .filter((step) => step.stepIndex === stepIndex)
            .flatMap((step) => step.llmCalls)
            .filter((node) => !epochId || !node.epochId || node.epochId === epochId)
        : [];
    let node = candidates.find(
      (candidate) =>
        !candidate.debugTrace &&
        candidate.assistantText !== undefined &&
        candidate.stepIndex !== undefined,
    );
    if (!node) {
      const step = ensureStep(env, stepIndex ?? 0, epochId);
      node = createLlmCall(env, step, {
        stepIndex: stepIndex ?? step.stepIndex,
        epochId,
        modelId: typeof data.model_id === "string" ? data.model_id : undefined,
        providerId: typeof data.provider_id === "string" ? data.provider_id : undefined,
      });
    }
    node.debugTrace = data;
    node.casRefs = payload.cas_refs ?? [];
    node.requestCasRef = data.request_cas ?? null;
    node.wireRequestCasRef = data.wire_request_cas ?? null;
    node.attempt = typeof data.attempt === "number" ? data.attempt : node.attempt;
    if (typeof data.model_id === "string" && !node.modelId) node.modelId = data.model_id;
    if (typeof data.provider_id === "string" && !node.providerId) node.providerId = data.provider_id;
    if (typeof data.step_index === "number" && node.stepIndex === undefined) {
      node.stepIndex = data.step_index;
    }
    if (data.usage !== undefined && node.usage === undefined) node.usage = data.usage;
    if (typeof data.finish_reason === "string" && node.finishReason === undefined) {
      node.finishReason = data.finish_reason;
    }
    touch(node, env.global_seq);
  };

  for (const env of threadFacts) {
    const payload = env.payload;
    switch (payload.kind) {
      case "user_input_accepted": {
        const turn = ensureTurn(env);
        turn.userInput = payloadText(payload.content);
        touch(turn, env.global_seq);
        break;
      }
      case "turn_started": {
        const turn = ensureTurn(env);
        turn.status = "running";
        touch(turn, env.global_seq);
        break;
      }
      case "turn_completed": {
        const turn = ensureTurn(env);
        turn.status = "completed";
        turn.totalSteps = payload.total_steps;
        touch(turn, env.global_seq);
        break;
      }
      case "turn_cancelled": {
        const turn = ensureTurn(env);
        turn.status = "cancelled";
        touch(turn, env.global_seq);
        break;
      }
      case "budget_exhausted": {
        const turn = ensureTurn(env);
        turn.status = "budget_exhausted";
        touch(turn, env.global_seq);
        break;
      }
      case "step_started": {
        const step = ensureStep(env, payload.step_index, payload.epoch_id);
        touch(step, env.global_seq);
        break;
      }
      case "step_completed": {
        const step = ensureStep(env, payload.step_index);
        step.hasMoreWork = payload.has_more_work;
        touch(step, env.global_seq);
        break;
      }
      case "llm_call_committed": {
        const stepIndex = payload.step_index ?? currentStepIndex();
        const step = ensureStep(env, stepIndex, payload.epoch_id);
        const fields: Partial<TraceLlmCall> = {
          stepIndex,
          epochId: payload.epoch_id,
          modelId: payload.model_id,
          assistantText: payloadText(payload.assistant_text),
          reasoning: payload.reasoning ? payloadText(payload.reasoning) : undefined,
          finishReason: payload.finish_reason,
        };
        if (payload.usage !== undefined) fields.usage = payload.usage;
        const pendingTrace = [...step.llmCalls]
          .reverse()
          .find(
            (candidate) =>
              Boolean(candidate.debugTrace) &&
              candidate.assistantText === undefined &&
              candidate.debugTrace?.ok !== false,
          );
        let node: TraceLlmCall;
        if (pendingTrace) {
          node = Object.assign(pendingTrace, fields);
          node.label = `LLM ${payload.model_id}`;
          node.correlationId = env.correlation_id;
        } else {
          node = createLlmCall(env, step, fields);
        }
        touch(node, env.global_seq);
        break;
      }
      case "tool_call_planned": {
        const stepIndex = payload.step_index ?? currentStepIndex();
        const step = ensureStep(env, stepIndex);
        const existing = toolNodes.get(payload.tool_call_id);
        if (existing) {
          existing.wireName = payload.wire_name;
          existing.status = "planned";
          existing.argumentsText = payloadText(payload.arguments);
          touch(existing, env.global_seq);
        } else {
          const node: TraceToolCall = {
            kind: "tool_call",
            id: `tool:${payload.tool_call_id}`,
            toolCallId: payload.tool_call_id,
            wireName: payload.wire_name,
            stepIndex,
            sideEffect: payload.side_effect,
            label: `工具 ${payload.wire_name}`,
            factSeqs: [env.global_seq],
            correlationId: env.correlation_id,
            children: [],
            status: "planned",
            argumentsText: payloadText(payload.arguments),
          };
          step.toolCalls.push(node);
          addChild(step, node);
          toolNodes.set(payload.tool_call_id, node);
        }
        break;
      }
      case "tool_call_completed": {
        const existing = toolNodes.get(payload.tool_call_id);
        if (existing) {
          existing.wireName = payload.wire_name;
          existing.status = "completed";
          existing.outputText = payloadText(payload.output);
          existing.isError = payload.is_error;
          existing.exitCode = payload.exit_code ?? null;
          existing.durationMs = payload.duration_ms;
          touch(existing, env.global_seq);
        } else {
          const step = ensureStep(env, currentStepIndex());
          const node: TraceToolCall = {
            kind: "tool_call",
            id: `tool:${payload.tool_call_id}`,
            toolCallId: payload.tool_call_id,
            wireName: payload.wire_name,
            stepIndex: step.stepIndex,
            label: `工具 ${payload.wire_name}`,
            factSeqs: [env.global_seq],
            correlationId: env.correlation_id,
            children: [],
            status: "completed",
            outputText: payloadText(payload.output),
            isError: payload.is_error,
            exitCode: payload.exit_code ?? null,
            durationMs: payload.duration_ms,
          };
          step.toolCalls.push(node);
          addChild(step, node);
          toolNodes.set(payload.tool_call_id, node);
        }
        break;
      }
      case "tool_call_aborted": {
        const existing = toolNodes.get(payload.tool_call_id);
        if (existing) {
          existing.wireName = payload.wire_name;
          existing.status = "aborted";
          existing.reason = payload.reason;
          existing.isError = true;
          existing.durationMs = payload.duration_ms;
          touch(existing, env.global_seq);
        } else {
          const step = ensureStep(env, currentStepIndex());
          const node: TraceToolCall = {
            kind: "tool_call",
            id: `tool:${payload.tool_call_id}`,
            toolCallId: payload.tool_call_id,
            wireName: payload.wire_name,
            stepIndex: step.stepIndex,
            label: `工具 ${payload.wire_name}`,
            factSeqs: [env.global_seq],
            correlationId: env.correlation_id,
            children: [],
            status: "aborted",
            reason: payload.reason,
            isError: true,
            durationMs: payload.duration_ms,
          };
          step.toolCalls.push(node);
          addChild(step, node);
          toolNodes.set(payload.tool_call_id, node);
        }
        break;
      }
      case "decision_requested": {
        const step = ensureStep(env, currentStepIndex());
        const node: TraceDecision = {
          kind: "decision",
          id: `decision:${payload.decision_token}`,
          decisionToken: payload.decision_token,
          toolCallId: payload.tool_call_id ?? null,
          requestKind: payload.request_kind,
          policyHash: payload.policy_hash,
          summary: payload.summary,
          status: "pending",
          label: `决策 ${payload.request_kind}`,
          factSeqs: [env.global_seq],
          correlationId: env.correlation_id,
          children: [],
        };
        step.decisions.push(node);
        addChild(step, node);
        decisionNodes.set(payload.decision_token, node);
        break;
      }
      case "decision_resolved": {
        const existing = decisionNodes.get(payload.decision_token);
        if (existing) {
          existing.status = "resolved";
          existing.outcome = payload.outcome;
          existing.actor = payload.actor ?? null;
          existing.reason = payload.reason ?? null;
          if (payload.tool_call_id) existing.toolCallId = payload.tool_call_id;
          touch(existing, env.global_seq);
        } else {
          const step = ensureStep(env, currentStepIndex());
          const node: TraceDecision = {
            kind: "decision",
            id: `decision:${payload.decision_token}`,
            decisionToken: payload.decision_token,
            toolCallId: payload.tool_call_id ?? null,
            status: "resolved",
            outcome: payload.outcome,
            actor: payload.actor ?? null,
            reason: payload.reason ?? null,
            label: "决策收口",
            factSeqs: [env.global_seq],
            correlationId: env.correlation_id,
            children: [],
          };
          step.decisions.push(node);
          addChild(step, node);
          decisionNodes.set(payload.decision_token, node);
        }
        break;
      }
      case "context_epoch_opened": {
        if (implicitEpoch && currentEpoch && currentEpoch.turns.length === 0) {
          root.epochs = root.epochs.filter((epoch) => epoch !== currentEpoch);
          root.children = root.children.filter((child) => child !== (currentEpoch as TraceNode));
          implicitEpoch = false;
        }
        const epoch: TraceEpoch = {
          kind: "epoch",
          id: `epoch:${payload.epoch_id}`,
          epochId: payload.epoch_id,
          epochIndex: payload.epoch_index,
          modelId: payload.model_id,
          status: "active",
          startSeq: payload.start_seq,
          label: `上下文段 ${payload.epoch_index}`,
          factSeqs: [env.global_seq],
          correlationId: env.correlation_id,
          children: [],
          turns: [],
        };
        root.epochs.push(epoch);
        addChild(root, epoch);
        currentEpoch = epoch;
        currentTurn = null;
        currentStep = null;
        break;
      }
      case "context_epoch_compacted": {
        const epoch =
          root.epochs.find((item) => item.epochId === payload.closed_epoch_id) ??
          currentEpoch;
        if (epoch) {
          epoch.status = "compacted";
          epoch.endSeq = payload.end_seq;
          epoch.strategy = payload.strategy;
          epoch.tokensBefore = payload.tokens_before;
          epoch.tokensAfter = payload.tokens_after;
          touch(epoch, env.global_seq);
        }
        break;
      }
      case "extension_fact": {
        if (payload.namespace === "debug.llm_trace" && payload.ext_type === "call") {
          attachDebugTrace(env, payload);
        }
        break;
      }
      default:
        break;
    }
  }

  return root;
}

export function traceChildren(node: TraceNode): TraceNode[] {
  return node.children;
}

export interface TraceDifference {
  path: string;
  left: unknown;
  right: unknown;
}

export interface UsageDelta {
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  cost_micros: number;
}

export interface TraceComparisonSummary {
  leftKind: TraceNodeKind;
  rightKind: TraceNodeKind;
  leftModelId: string | null;
  rightModelId: string | null;
  leftDurationMs: number | null;
  rightDurationMs: number | null;
  tokenDelta: UsageDelta;
}

export interface TraceComparison {
  equal: boolean;
  changed: boolean;
  differences: TraceDifference[];
  summary: TraceComparisonSummary;
}

const VOLATILE_KEYS = new Set(["id", "label", "factSeqs", "correlationId", "children"]);

function stripVolatile(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(stripVolatile);
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      if (VOLATILE_KEYS.has(key)) continue;
      if (entry === undefined) continue;
      out[key] = stripVolatile(entry);
    }
    return out;
  }
  return value;
}

function joinPath(base: string, key: string): string {
  if (!base) return key;
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(key) ? `${base}.${key}` : `${base}.${key}`;
}

function diffValues(left: unknown, right: unknown, path: string, out: TraceDifference[]): void {
  if (left === right) return;
  const leftIsArray = Array.isArray(left);
  const rightIsArray = Array.isArray(right);
  if (leftIsArray && rightIsArray) {
    const max = Math.max(left.length, right.length);
    for (let index = 0; index < max; index += 1) {
      const childPath = `${path}[${index}]`;
      if (index >= left.length) {
        out.push({ path: childPath, left: undefined, right: right[index] });
      } else if (index >= right.length) {
        out.push({ path: childPath, left: left[index], right: undefined });
      } else {
        diffValues(left[index], right[index], childPath, out);
      }
    }
    return;
  }
  const leftIsObject = left !== null && typeof left === "object";
  const rightIsObject = right !== null && typeof right === "object";
  if (leftIsObject && rightIsObject) {
    const leftRecord = left as Record<string, unknown>;
    const rightRecord = right as Record<string, unknown>;
    const keys = Array.from(
      new Set([...Object.keys(leftRecord), ...Object.keys(rightRecord)]),
    ).sort();
    for (const key of keys) {
      const childPath = joinPath(path, key);
      if (!(key in leftRecord)) {
        out.push({ path: childPath, left: undefined, right: rightRecord[key] });
      } else if (!(key in rightRecord)) {
        out.push({ path: childPath, left: leftRecord[key], right: undefined });
      } else {
        diffValues(leftRecord[key], rightRecord[key], childPath, out);
      }
    }
    return;
  }
  out.push({ path: path || "$", left, right });
}

function usageFrom(value: unknown): Required<UsageDelta> {
  const record = (value ?? {}) as Record<string, unknown>;
  const number = (key: string): number =>
    typeof record[key] === "number" ? (record[key] as number) : 0;
  return {
    input_tokens: number("input_tokens"),
    output_tokens: number("output_tokens"),
    cache_read_tokens: number("cache_read_tokens"),
    cache_write_tokens: number("cache_write_tokens"),
    cost_micros: number("cost_micros"),
  };
}

interface CollectedMetrics {
  modelId: string | null;
  durationMs: number | null;
  usage: Required<UsageDelta>;
}

function collectMetrics(node: TraceNode | null | undefined, metrics: CollectedMetrics): void {
  if (!node) return;
  if (node.kind === "tool_call" && typeof node.durationMs === "number") {
    metrics.durationMs = (metrics.durationMs ?? 0) + node.durationMs;
  }
  if (node.kind === "llm_call") {
    if (!metrics.modelId && node.modelId) metrics.modelId = node.modelId;
    const debug = node.debugTrace;
    if (typeof debug?.duration_ms === "number") {
      metrics.durationMs = (metrics.durationMs ?? 0) + debug.duration_ms;
    }
    const usage = usageFrom(node.usage ?? debug?.usage);
    metrics.usage.input_tokens += usage.input_tokens;
    metrics.usage.output_tokens += usage.output_tokens;
    metrics.usage.cache_read_tokens += usage.cache_read_tokens;
    metrics.usage.cache_write_tokens += usage.cache_write_tokens;
    metrics.usage.cost_micros += usage.cost_micros;
  }
  for (const child of node.children) collectMetrics(child, metrics);
}

export function compareTraceNodes(
  left: TraceNode | null | undefined,
  right: TraceNode | null | undefined,
): TraceComparison {
  const differences: TraceDifference[] = [];
  if (!left || !right) {
    if (left !== right) {
      differences.push({ path: "$", left: left ?? null, right: right ?? null });
    }
  } else {
    diffValues(stripVolatile(left), stripVolatile(right), "", differences);
  }
  const leftMetrics: CollectedMetrics = {
    modelId: null,
    durationMs: null,
    usage: usageFrom(null),
  };
  const rightMetrics: CollectedMetrics = {
    modelId: null,
    durationMs: null,
    usage: usageFrom(null),
  };
  collectMetrics(left, leftMetrics);
  collectMetrics(right, rightMetrics);
  const equal = differences.length === 0;
  return {
    equal,
    changed: !equal,
    differences,
    summary: {
      leftKind: left?.kind ?? "thread",
      rightKind: right?.kind ?? "thread",
      leftModelId: leftMetrics.modelId,
      rightModelId: rightMetrics.modelId,
      leftDurationMs: leftMetrics.durationMs,
      rightDurationMs: rightMetrics.durationMs,
      tokenDelta: {
        input_tokens: rightMetrics.usage.input_tokens - leftMetrics.usage.input_tokens,
        output_tokens: rightMetrics.usage.output_tokens - leftMetrics.usage.output_tokens,
        cache_read_tokens:
          rightMetrics.usage.cache_read_tokens - leftMetrics.usage.cache_read_tokens,
        cache_write_tokens:
          rightMetrics.usage.cache_write_tokens - leftMetrics.usage.cache_write_tokens,
        cost_micros: rightMetrics.usage.cost_micros - leftMetrics.usage.cost_micros,
      },
    },
  };
}

export const DECISION_SUMMARY_HIGHLIGHT_KEYS = [
  "command",
  "path",
  "reason",
  "risk_level",
  "scope",
] as const;

export interface DecisionSummaryEntry {
  key: string;
  value: string;
}

export interface DecisionSummaryPartition {
  highlights: DecisionSummaryEntry[];
  remaining: DecisionSummaryEntry[];
}

function summaryValueText(value: unknown): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean" || typeof value === "bigint") {
    return String(value);
  }
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

export function partitionDecisionSummary(
  summary: Record<string, unknown> | null | undefined,
): DecisionSummaryPartition {
  const source = summary ?? {};
  const highlightSet = new Set<string>(DECISION_SUMMARY_HIGHLIGHT_KEYS);
  const highlights: DecisionSummaryEntry[] = [];
  for (const key of DECISION_SUMMARY_HIGHLIGHT_KEYS) {
    if (Object.prototype.hasOwnProperty.call(source, key)) {
      highlights.push({ key, value: summaryValueText(source[key]) });
    }
  }
  const remaining: DecisionSummaryEntry[] = [];
  for (const [key, value] of Object.entries(source)) {
    if (highlightSet.has(key)) continue;
    remaining.push({ key, value: summaryValueText(value) });
  }
  return { highlights, remaining };
}

export type CompletionKind = "command" | "file" | "skill";

export interface CompletionCandidate {
  id?: string;
  name?: string;
  label?: string;
  path?: string;
  value?: string;
  description?: string;
  aliases?: readonly string[];
  keywords?: readonly string[];
}

export type CompletionLike = string | CompletionCandidate;

function stripTrigger(value: string): string {
  return value.replace(/^[/@$]/, "").toLowerCase();
}

function candidateLabels(kind: CompletionKind, item: CompletionLike): string[] {
  if (typeof item === "string") return [stripTrigger(item)];
  const labels: string[] = [];
  const push = (value: unknown) => {
    if (typeof value === "string" && value.length > 0) labels.push(stripTrigger(value));
  };
  if (kind === "file") {
    push(item.path);
    if (item.path) {
      const base = item.path.split("/").pop();
      if (base) push(base);
    }
    push(item.value);
  } else if (kind === "skill") {
    push(item.name);
    push(item.path);
    push(item.label);
  } else {
    push(item.name);
    push(item.label);
    push(item.value);
  }
  for (const alias of item.aliases ?? []) push(alias);
  for (const keyword of item.keywords ?? []) push(keyword);
  return labels.filter((label, index) => label.length > 0 && labels.indexOf(label) === index);
}

function labelScore(labels: readonly string[], needle: string): number {
  let best = Number.POSITIVE_INFINITY;
  for (const label of labels) {
    if (label === needle) return 0;
    if (label.startsWith(needle)) best = Math.min(best, 1);
    else if (label.includes(`/${needle}`)) best = Math.min(best, 2);
    else if (label.includes(needle)) best = Math.min(best, 3);
  }
  return best;
}

export function filterCompletions<T extends CompletionLike>(
  kind: CompletionKind,
  query: string,
  items: readonly T[],
): T[] {
  const needle = stripTrigger(query.trim());
  if (needle.length === 0) return [...items];
  const scored: Array<{ item: T; score: number; order: number }> = [];
  items.forEach((item, order) => {
    const labels = candidateLabels(kind, item);
    if (labels.length === 0) return;
    const score = labelScore(labels, needle);
    if (Number.isFinite(score)) scored.push({ item, score, order });
  });
  scored.sort((a, b) => a.score - b.score || a.order - b.order);
  return scored.map((entry) => entry.item);
}

// ~keep 以下纯选择器为 Wave 1 展示层提供无头归约：连续只读活动组聚合、安全工具参数解析、Footer 指标与 5 类异常横幅。

export interface ToolSummaryInput {
  wireName?: string;
  argumentsText?: string;
  outputText?: string;
  sideEffect?: string;
  durationMs?: number;
  exitCode?: number | null;
}

export interface ToolCallSummary {
  wireName: string;
  target: string;
  meta: string;
  addedLines?: number;
  removedLines?: number;
  writtenLines?: number;
  codeSource?: string;
  codeLineCount?: number;
}

function tryParseJsonObject(raw?: string): Record<string, unknown> | null {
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

function lineCount(text: string): number {
  if (!text) return 0;
  return text.split("\n").length;
}

export function summarizeToolCall(input: ToolSummaryInput): ToolCallSummary {
  const wireName = input.wireName ?? "tool";
  const args = tryParseJsonObject(input.argumentsText);
  const str = (key: string): string => {
    const val = args?.[key];
    return typeof val === "string" ? val : "";
  };
  const num = (key: string): number | null => {
    const val = args?.[key];
    return typeof val === "number" && Number.isFinite(val) ? val : null;
  };

  const filePath = str("path") || str("file_path") || str("target_file");
  if (wireName === "read") {
    const offset = num("offset") ?? num("start_line");
    const limit = num("limit") ?? num("end_line");
    const range =
      offset !== null && limit !== null
        ? ` (L${offset}–L${offset + limit - 1})`
        : offset !== null
          ? ` (L${offset}+)`
          : "";
    return { wireName, target: `${filePath}${range}`.trim(), meta: "" };
  }
  if (wireName === "edit" || wireName === "edit_guided") {
    const oldStr = str("old_string") || str("target") || str("old_text");
    const newStr = str("new_string") || str("replacement") || str("new_text");
    const added = newStr ? lineCount(newStr) : 0;
    const removed = oldStr ? lineCount(oldStr) : 0;
    const meta = added > 0 || removed > 0 ? `+${added} -${removed}` : "";
    return { wireName, target: filePath, meta, addedLines: added, removedLines: removed };
  }
  if (wireName === "write") {
    const content = str("content");
    const lines = content ? lineCount(content) : 0;
    return {
      wireName,
      target: filePath,
      meta: lines > 0 ? `新建 ${lines} 行` : "",
      writtenLines: lines,
    };
  }
  if (wireName === "glob") {
    const pattern = str("pattern") || str("glob") || filePath;
    return { wireName, target: pattern, meta: "" };
  }
  if (wireName === "grep") {
    const pattern = str("pattern") || str("query");
    const scope = filePath ? ` in ${filePath}` : "";
    return { wireName, target: pattern ? `"${pattern}"${scope}` : scope.trim(), meta: "" };
  }
  if (wireName === "bash" || wireName === "shell") {
    const cmd = str("command") || str("cmd") || (input.argumentsText ?? "").trim();
    const meta =
      typeof input.exitCode === "number" && input.exitCode !== 0 ? `exit ${input.exitCode}` : "";
    return { wireName, target: cmd, meta };
  }
  if (wireName === "run_code") {
    const code = str("code") || str("script");
    const lines = code ? lineCount(code) : 0;
    return {
      wireName,
      target: "脚本执行",
      meta: lines > 0 ? `${lines} 行 JS` : "",
      codeSource: code || undefined,
      codeLineCount: lines,
    };
  }
  if (wireName === "surface") {
    // ~keep surface 行展示完整参数 JSON，由视图按可用宽度折行，不在此处硬切到 80 字符。
    return { wireName, target: input.argumentsText ?? "", meta: "" };
  }
  return {
    wireName,
    target: filePath || (input.argumentsText ?? "").slice(0, 80),
    meta: "",
  };
}

export interface GroupableTranscriptItem {
  id: string;
  role: string;
  wireName?: string;
  sideEffect?: string;
  durationMs?: number;
  isError?: boolean;
}

export type GroupedTranscriptEntry<T extends GroupableTranscriptItem> =
  | { kind: "item"; item: T }
  | {
      kind: "activity_group";
      id: string;
      items: T[];
      counts: Record<string, number>;
      summaryLabel: string;
      totalDurationMs: number;
    };

const READ_ONLY_WIRE_NAMES = new Set(["read", "glob", "grep"]);

function isReadOnlyGroupable(item: GroupableTranscriptItem): boolean {
  if (item.role !== "tool" || item.isError) return false;
  if (item.sideEffect === "read_only") return true;
  return typeof item.wireName === "string" && READ_ONLY_WIRE_NAMES.has(item.wireName);
}

export function groupTranscriptItems<T extends GroupableTranscriptItem>(
  items: readonly T[],
): GroupedTranscriptEntry<T>[] {
  const out: GroupedTranscriptEntry<T>[] = [];
  let run: T[] = [];

  const flush = () => {
    if (run.length === 0) return;
    if (run.length === 1) {
      out.push({ kind: "item", item: run[0] });
    } else {
      const counts: Record<string, number> = {};
      let totalDurationMs = 0;
      for (const entry of run) {
        const name = entry.wireName ?? "tool";
        counts[name] = (counts[name] ?? 0) + 1;
        totalDurationMs += entry.durationMs ?? 0;
      }
      const breakdown = Object.entries(counts)
        .map(([name, count]) => `${name}×${count}`)
        .join(", ");
      out.push({
        kind: "activity_group",
        id: `group:${run[0].id}:${run.length}`,
        items: run.slice(),
        counts,
        summaryLabel: `探索了 ${run.length} 项 · ${breakdown}`,
        totalDurationMs,
      });
    }
    run = [];
  };

  for (const item of items) {
    if (isReadOnlyGroupable(item)) {
      run.push(item);
    } else {
      flush();
      out.push({ kind: "item", item });
    }
  }
  flush();
  return out;
}

export interface FooterMetricsInput {
  threadStatus: ThreadStatus;
  activeModelId?: string | null;
  activeReasoningEffort?: string | null;
  models?: ListModelsResponse | null;
  meter: ResourceMeter;
  pendingDecisionCount: number;
  connectionState?: "connected" | "reconnecting" | "disconnected";
}

export interface FooterMetrics {
  statusLabel: string;
  statusTone: "success" | "primary" | "warning" | "danger";
  modelLabel: string;
  effortLabel: string | null;
  contextPercent: number | null;
  contextBar: string;
  cachePercent: number | null;
  costText: string;
  narrowAlert: string | null;
}

export function formatFooterMetrics(input: FooterMetricsInput): FooterMetrics {
  const statusMap: Record<
    ThreadStatus,
    { label: string; tone: FooterMetrics["statusTone"]; alert: string | null }
  > = {
    idle: { label: "ready", tone: "success", alert: null },
    running: { label: "running", tone: "primary", alert: null },
    waiting_decision: { label: "decision", tone: "warning", alert: "待决策" },
    needs_recovery: { label: "recovery", tone: "danger", alert: "待恢复" },
    budget_exhausted: { label: "limit", tone: "danger", alert: "预算熔断" },
    archived: { label: "archived", tone: "warning", alert: null },
  };
  const base = statusMap[input.threadStatus] ?? statusMap.idle;
  const activeModelId =
    input.activeModelId || input.models?.default_model_id || "model";
  const catalogEntry = input.models?.models.find((item) => item.model_id === activeModelId);
  const modelLabel = catalogEntry?.display_name || activeModelId;
  const windowLimit =
    input.meter.context_window_limit ?? catalogEntry?.context_window ?? null;
  const contextPercent =
    windowLimit && windowLimit > 0
      ? Math.min(100, Math.round((input.meter.active_context_tokens_est / windowLimit) * 100))
      : null;
  const filled = contextPercent !== null ? Math.round((contextPercent / 100) * 6) : 0;
  const contextBar = `${"━".repeat(filled)}${"─".repeat(Math.max(0, 6 - filled))}`;
  const totalIn = input.meter.total_input_tokens;
  const cachePercent =
    totalIn > 0
      ? Math.min(100, Math.round((input.meter.total_cached_tokens / totalIn) * 100))
      : null;
  const costText = `$${(input.meter.total_cost_micros / 1_000_000).toFixed(2)}`;
  let narrowAlert = base.alert;
  if (input.connectionState === "disconnected") narrowAlert = "已断连";
  else if (input.connectionState === "reconnecting") narrowAlert = "重连中";
  else if (input.pendingDecisionCount > 0) narrowAlert = `待决策×${input.pendingDecisionCount}`;

  return {
    statusLabel: base.label,
    statusTone:
      input.connectionState && input.connectionState !== "connected" ? "warning" : base.tone,
    modelLabel,
    effortLabel: input.activeReasoningEffort || null,
    contextPercent,
    contextBar,
    cachePercent,
    costText,
    narrowAlert,
  };
}

export type InlineBannerKind =
  | "missing_api_key"
  | "host_disconnected"
  | "rate_limited"
  | "budget_exhausted"
  | "needs_recovery";

export interface InlineBannerState {
  kind: InlineBannerKind;
  tone: "warning" | "danger";
  title: string;
  detail: string;
}

export interface InlineBannerInput {
  threadStatus: ThreadStatus;
  connectionState: "connected" | "reconnecting" | "disconnected";
  missingApiKey: boolean;
  rateLimitMessage?: string | null;
}

export function classifyInlineBanner(input: InlineBannerInput): InlineBannerState | null {
  if (input.connectionState !== "connected") {
    return {
      kind: "host_disconnected",
      tone: "warning",
      title: input.connectionState === "reconnecting" ? "正在重连本地守护进程" : "与本地守护进程断开连接",
      detail: "连接恢复后将自动按水位补齐遗漏事件，历史内容仍可浏览。",
    };
  }
  if (input.threadStatus === "needs_recovery") {
    return {
      kind: "needs_recovery",
      tone: "danger",
      title: "会话存在未确认的异常中断任务",
      detail: "请先在下方确认或放弃待恢复动作，再继续执行。",
    };
  }
  if (input.threadStatus === "budget_exhausted") {
    return {
      kind: "budget_exhausted",
      tone: "danger",
      title: "已触发资源或重试熔断上限",
      detail: "可在 Inspect 查看详细开销，或新建/分叉对话继续。",
    };
  }
  if (input.rateLimitMessage) {
    return {
      kind: "rate_limited",
      tone: "warning",
      title: "模型服务触发限流 (HTTP 429)",
      detail: input.rateLimitMessage,
    };
  }
  if (input.missingApiKey) {
    return {
      kind: "missing_api_key",
      tone: "warning",
      title: "当前未配置可用模型 API Key",
      detail: "你仍可自由浏览历史对话，按 /model 查看所需环境变量配置提示。",
    };
  }
  return null;
}
