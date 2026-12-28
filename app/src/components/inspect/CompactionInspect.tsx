// ~keep
// Inspect · 压缩审计：展示压缩操作、程序保障与摘要助手与 LLM API 的真实请求/响应/用量。

import { computed, effect, Scroll, Text, View } from "nsh";
import type { AppStore } from "../../store";
import {
  compactionMetadataFromRollup,
  compactionToolDecisionLabel,
  compactionToolPolicyLabel,
  compactionTriggerLabel,
  formatApproxTokens,
  formatAuditMessage,
  formatCompactionRatio,
  formatCompactionUsage,
  formatExactTokens,
} from "../../compaction";
import { CollapsibleRow } from "../../ui";
import { INSPECT_IDS } from "./ids";

export function CompactionInspect(props: { store: AppStore }) {
  const open = computed(() => props.store.isItemExpanded("inspect:compaction"));
  const metadata = computed(() =>
    compactionMetadataFromRollup(props.store.activeEpoch()?.rollup),
  );
  const audit = computed(() => props.store.compactionAudit());
  const auditError = computed(() => props.store.compactionAuditError());
  const auditRef = computed(
    () => props.store.compactionAuditRef() ?? metadata()?.audit_cas_ref ?? null,
  );
  const hasPanel = computed(
    () =>
      metadata() !== null ||
      audit() !== null ||
      auditError() !== null ||
      auditRef() !== null,
  );

  effect(() => {
    if (!open()) return;
    const ref = auditRef();
    if (!ref) return;
    if (
      props.store.compactionAuditRef() === ref &&
      (props.store.compactionAudit() || props.store.compactionAuditError())
    ) {
      return;
    }
    void props.store.loadCompactionAudit(ref);
  });

  const summary = computed(
    () => audit()?.response?.assistant_text?.trim() || metadata()?.summary_preview?.trim() || "",
  );
  const pluginLabel = computed(() => {
    const current = audit();
    const id = current?.plugin_id ?? metadata()?.plugin_id ?? "";
    const version = current?.plugin_version ?? metadata()?.plugin_version ?? "";
    if (!id) return "";
    return version ? `${id}@${version}` : id;
  });
  const sourceLabel = computed(() => {
    const current = audit();
    if (!current) return "";
    const range =
      typeof current.source_seq_start === "number" && typeof current.source_seq_end === "number"
        ? `thread_seq ${current.source_seq_start}..=${current.source_seq_end}`
        : "";
    return [
      current.source_thread_id ? `线程 ${current.source_thread_id}` : "",
      current.source_epoch_id ? `纪元 ${current.source_epoch_id}` : "",
      range,
    ]
      .filter(Boolean)
      .join(" · ");
  });
  const routeLabel = computed(() => {
    const current = audit();
    if (!current) return "";
    const parts = [
      current.model_id ? `模型 ${current.model_id}` : "",
      current.provider_id ? `Provider ${current.provider_id}` : "",
    ];
    return parts.filter(Boolean).join(" · ");
  });
  const metricsLabel = computed(() => {
    const current = audit();
    const meta = metadata();
    const before = current?.tokens_before_estimate ?? meta?.tokens_before;
    const after = current?.tokens_after_estimate ?? meta?.tokens_after;
    const ratio = current?.approximate_ratio ?? meta?.ratio;
    const retained = current?.retained_user_turns ?? meta?.retained_user_turns ?? 0;
    const parts: string[] = [];
    if (typeof before === "number" && typeof after === "number") {
      parts.push(`${formatApproxTokens(before)} → ${formatApproxTokens(after)} tokens（估算）`);
    }
    if (typeof ratio === "number") parts.push(formatCompactionRatio(ratio));
    if (retained > 0) parts.push(`保留最近 ${retained} 个用户轮次`);
    return parts.join(" · ");
  });
  const usageLabel = computed(() => {
    const current = audit()?.total_usage ?? audit()?.response?.usage ?? metadata()?.usage;
    if (!current) return "";
    const rounds = audit()?.rounds?.length ?? 0;
    const lead =
      rounds > 1
        ? `摘要分叉共 ${rounds} 轮 API 调用，合计用量（确定值）：`
        : "摘要调用实际用量（API 返回的确定值）：";
    return `${lead}${formatCompactionUsage(current)}`;
  });
  const operationsLine = computed(() => {
    const current = audit();
    if (!current) return "";
    const instructions = current.instructions?.trim();
    return [
      "摘要助手在原请求前缀之后生成交接摘要；下方列出真实策略与工具门裁决。",
      instructions ? `用户附加压缩重点：${instructions}` : "",
    ]
      .filter(Boolean)
      .join(" ");
  });
  const policyLine = computed(() => {
    const current = audit();
    const meta = metadata();
    const trigger = current?.trigger ?? meta?.trigger;
    const toolPolicy = current?.tool_policy ?? meta?.tool_policy;
    const prefixPreserved = current?.prefix_preserved ?? meta?.prefix_preserved;
    const parts = [
      trigger ? `触发：${compactionTriggerLabel(trigger)}` : "",
      toolPolicy ? `工具门：${compactionToolPolicyLabel(toolPolicy)}` : "",
      typeof prefixPreserved === "boolean"
        ? prefixPreserved
          ? "前缀：保留原请求前缀"
          : "前缀：未复用原模型路由前缀"
        : "",
    ];
    return parts.filter(Boolean).join(" · ");
  });
  const prefixHashLabel = computed(() => {
    const hash = audit()?.prefix_hash ?? metadata()?.prefix_hash;
    if (!hash) return "";
    return `前缀指纹：${hash.slice(0, 16)}…`;
  });
  const toolStatsLabel = computed(() => {
    const current = audit();
    const meta = metadata();
    const requested = current?.tool_calls_requested ?? meta?.tool_calls_requested;
    if (typeof requested !== "number") return "";
    const denied = current?.tool_calls_denied ?? meta?.tool_calls_denied ?? 0;
    const executed = current?.tool_calls_executed ?? meta?.tool_calls_executed ?? 0;
    const rounds = current?.tool_rounds ?? meta?.tool_rounds ?? 0;
    return `工具调用：请求 ${requested} · 拒绝 ${denied} · 临时执行 ${executed} · 工具轮次 ${rounds}`;
  });
  const toolDecisionItems = computed(() =>
    (audit()?.rounds ?? [])
      .flatMap((round, roundIndex) =>
        (round.tool_decisions ?? []).map((decision, decisionIndex) => ({
          id: `tool-decision-${round.round ?? roundIndex}-${decisionIndex}`,
          line: compactionToolDecisionLabel({
            ...decision,
            round: decision.round ?? round.round,
          }),
        })),
      ),
  );
  const requestLabel = computed(() => {
    const request = audit()?.request;
    if (!request) return "";
    return [
      request.fingerprint?.model_id ? `模型 ${request.fingerprint.model_id}` : "",
      typeof request.max_output_tokens === "number"
        ? `max output tokens ${request.max_output_tokens}`
        : "",
      typeof request.immutable_prefix_messages === "number"
        ? `不可变前缀消息 ${request.immutable_prefix_messages} 条`
        : "",
      `tools ${request.tools?.length ?? 0}`,
      `temperature ${request.temperature ?? 0}`,
    ]
      .filter(Boolean)
      .join(" · ");
  });
  const systemPrompt = computed(() => (audit()?.request?.system_blocks ?? []).join("\n\n"));
  const userMessages = computed(() => {
    const messages = audit()?.request?.messages ?? [];
    const user = messages.filter((message) => message.role === "user");
    return user.map(formatAuditMessage).join("\n\n");
  });
  const otherMessages = computed(() => {
    const messages = audit()?.request?.messages ?? [];
    return messages
      .filter((message) => message.role !== "user")
      .map(formatAuditMessage)
      .join("\n\n");
  });
  const responseText = computed(() => audit()?.response?.assistant_text ?? "");
  const responseReasoning = computed(() => audit()?.response?.reasoning ?? "");
  const responseMeta = computed(() => {
    const response = audit()?.response;
    if (!response) return "";
    const usage = response.usage;
    const finishReason =
      typeof response.finish_reason === "string"
        ? response.finish_reason
        : response.finish_reason && typeof response.finish_reason === "object"
          ? String(
              (response.finish_reason as { reason?: unknown }).reason ??
                response.finish_reason,
            )
          : "";
    return [
      response.model_id ? `响应模型 ${response.model_id}` : "",
      response.provider_id ? `Provider ${response.provider_id}` : "",
      typeof response.tool_calls === "number" ? `tool_calls ${response.tool_calls}` : "",
      finishReason ? `finish_reason ${finishReason}` : "",
      usage
        ? `输出 ${formatExactTokens(usage.output_tokens)} tokens · 输入 ${formatExactTokens(usage.input_tokens)} tokens`
        : "",
    ]
      .filter(Boolean)
      .join(" · ");
  });
  const guarantees = computed(() => {
    const current = audit()?.guarantees ?? [];
    if (current.length > 0) return current;
    return [
      "摘要分叉保留当前请求的 system、工具目录与消息前缀，只在尾部追加压缩指令。",
      "压缩模式工具调用由 Harness 工具门最终裁决；默认拒绝全部工具，不产生主线程工具事实或文件副作用。",
      "旧纪元事实只做遮蔽，原始事实与交接正文写入账本与 CAS。",
      "ContextEpochCompacted 与 ContextEpochOpened 在同一事务提交。",
      "摘要调用失败时当前纪元保持不变，可安全重试。",
    ];
  });
  const planLine = computed(() => {
    const current = audit();
    return [
      pluginLabel(),
      current?.source_seq_start !== undefined && current?.source_seq_end !== undefined
        ? "原子切换旧纪元并开启新纪元"
        : "",
    ]
      .filter(Boolean)
      .join(" · ");
  });

  return (
    <If when={hasPanel()}>
      {() => (
        <View class="gap-1">
          <CollapsibleRow
            testID={INSPECT_IDS.compactionPanel}
            triggerTestID={INSPECT_IDS.compactionTrigger}
            open={open()}
            title="上下文压缩审计"
            detail={planLine()}
            statusIcon="brand"
            statusTone="primary"
            accessibilityLabel="上下文压缩审计"
            onToggle={() => props.store.setItemExpanded("inspect:compaction", !open())}
          >
            <Scroll style={{ maxHeight: 340 }}>
              <View class="gap-2 pr-1">
                <If when={auditError() !== null && audit() === null}>
                  {() => (
                    <Text
                      testID={INSPECT_IDS.compactionError}
                      class="select-text text-xs text-destructive"
                    >
                      {`读取压缩审计失败：${auditError()}`}
                    </Text>
                  )}
                </If>
                <If when={audit() === null && auditError() === null}>
                  {() => (
                    <Text
                      testID={INSPECT_IDS.compactionLoading}
                      class="select-none text-xs text-muted-foreground"
                    >
                      正在读取压缩审计记录
                    </Text>
                  )}
                </If>
                <If when={summary().length > 0 || metricsLabel().length > 0}>
                  {() => (
                    <View class="gap-0.5 rounded-(--radius) bg-muted px-2 py-1.5">
                      <Text class="select-none text-xs font-semibold text-foreground">
                        摘要与估算
                      </Text>
                      <If when={summary().length > 0}>
                        {() => (
                          <Text
                            testID={INSPECT_IDS.compactionSummary}
                            class="select-text text-xs text-foreground"
                          >
                            {summary()}
                          </Text>
                        )}
                      </If>
                      <If when={metricsLabel().length > 0}>
                        {() => (
                          <Text class="select-text text-xs text-muted-foreground">
                            {metricsLabel()}
                          </Text>
                        )}
                      </If>
                      <If when={usageLabel().length > 0}>
                        {() => (
                          <Text class="select-text text-xs text-muted-foreground">
                            {usageLabel()}
                          </Text>
                        )}
                      </If>
                    </View>
                  )}
                </If>
                <View
                  testID={INSPECT_IDS.compactionOperations}
                  class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1.5"
                >
                  <Text class="select-none text-xs font-semibold text-foreground">
                    Agent 操作
                  </Text>
                  <If when={sourceLabel().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-foreground">
                        {`来源：${sourceLabel()}`}
                      </Text>
                    )}
                  </If>
                  <If when={routeLabel().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {routeLabel()}
                      </Text>
                    )}
                  </If>
                  <If when={operationsLine().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {operationsLine()}
                      </Text>
                    )}
                  </If>
                  <If when={pluginLabel().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {`策略插件：${pluginLabel()}`}
                      </Text>
                    )}
                  </If>
                  <If when={policyLine().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {policyLine()}
                      </Text>
                    )}
                  </If>
                  <If when={prefixHashLabel().length > 0}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {prefixHashLabel()}
                      </Text>
                    )}
                  </If>
                  <If when={toolStatsLabel().length > 0}>
                    {() => (
                      <Text
                        testID={INSPECT_IDS.compactionToolStats}
                        class="select-text text-xs text-muted-foreground"
                      >
                        {toolStatsLabel()}
                      </Text>
                    )}
                  </If>
                  <If when={toolDecisionItems().length > 0}>
                    {() => (
                      <View testID={INSPECT_IDS.compactionToolDecisions} class="gap-0.5">
                        <Text class="select-none text-xs font-semibold text-muted-foreground">
                          工具门裁决
                        </Text>
                        <Each of={toolDecisionItems()} key={(entry) => entry.id}>
                          {(entry) => (
                            <Text class="select-text text-xs text-muted-foreground">
                              {`· ${entry().line}`}
                            </Text>
                          )}
                        </Each>
                      </View>
                    )}
                  </If>
                </View>
                <View
                  testID={INSPECT_IDS.compactionGuarantees}
                  class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1.5"
                >
                  <Text class="select-none text-xs font-semibold text-foreground">
                    程序保障
                  </Text>
                  <Each of={guarantees()} key={(entry) => entry}>
                    {(entry) => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {`· ${entry()}`}
                      </Text>
                    )}
                  </Each>
                  <If when={typeof audit()?.shrink_proof === "boolean"}>
                    {() => (
                      <Text class="select-text text-xs text-muted-foreground">
                        {`收缩证明：${
                          audit()?.shrink_proof_applicable === false
                            ? "不适用（极小上下文免检）"
                            : audit()?.shrink_proof
                              ? "通过"
                              : "未通过"
                        }`}
                      </Text>
                    )}
                  </If>
                </View>
                <View
                  testID={INSPECT_IDS.compactionCommunication}
                  class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1.5"
                >
                  <Text class="select-none text-xs font-semibold text-foreground">
                    与 LLM API 的实际沟通（摘要助手）
                  </Text>
                  <If
                    when={audit() === null}
                    else={
                      <View class="gap-1">
                        <If when={requestLabel().length > 0}>
                          {() => (
                            <Text class="select-text text-xs text-muted-foreground">
                              {`请求：${requestLabel()}`}
                            </Text>
                          )}
                        </If>
                        <Text class="select-none text-xs font-semibold text-muted-foreground">
                          System
                        </Text>
                        <Text class="select-text text-xs text-foreground">{systemPrompt()}</Text>
                        <Text class="select-none text-xs font-semibold text-muted-foreground">
                          User（摘要指令与背景）
                        </Text>
                        <Text class="select-text text-xs text-foreground">{userMessages()}</Text>
                        <If when={otherMessages().length > 0}>
                          {() => (
                            <Text class="select-text text-xs text-foreground">
                              {otherMessages()}
                            </Text>
                          )}
                        </If>
                        <Text class="select-none text-xs font-semibold text-muted-foreground">
                          Response（模型原文）
                        </Text>
                        <Text class="select-text text-xs text-foreground">{responseText()}</Text>
                        <If when={responseReasoning().length > 0}>
                          {() => (
                            <View class="gap-0.5">
                              <Text class="select-none text-xs font-semibold text-muted-foreground">
                                Reasoning
                              </Text>
                              <Text class="select-text text-xs text-muted-foreground">
                                {responseReasoning()}
                              </Text>
                            </View>
                          )}
                        </If>
                        <If when={responseMeta().length > 0}>
                          {() => (
                            <Text class="select-text text-xs text-muted-foreground">
                              {responseMeta()}
                            </Text>
                          )}
                        </If>
                      </View>
                    }
                  >
                    {() => (
                      <Text class="select-none text-xs text-muted-foreground">
                        展开后读取审计记录中的真实请求、响应与 usage。
                      </Text>
                    )}
                  </If>
                </View>
              </View>
            </Scroll>
          </CollapsibleRow>
        </View>
      )}
    </If>
  );
}
