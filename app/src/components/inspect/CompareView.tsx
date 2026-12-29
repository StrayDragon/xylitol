// ~keep
// Inspect · 并排对比：消费 compareTraceNodes 纯选择器展示双 Turn/Fork 的模型、effort、cache、费用、工具序列与 Diff 差异。

import { computed, effect, Scroll, signal, Text, View, windowSize } from "nsh";
import { buildTraceTree, compareTraceNodes } from "../../selectors";
import type { AppStore } from "../../store";
import { DiffCodeView, LAYOUT, TreeView } from "../../ui";
import { INSPECT_IDS } from "./ids";
import {
  cacheHitPercent,
  collectToolNames,
  comparableJson,
  flattenTraceNodes,
  formatCost,
  formatDuration,
  traceMetrics,
  traceNodeLabel,
  type TraceMetrics,
} from "./trace";

function formatValue(value: unknown): string {
  if (value === undefined) return "未设置";
  if (value === null) return "null";
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

function effortText(metrics: TraceMetrics, fallback: string | null): string {
  return metrics.effort ?? fallback ?? "—";
}

export function CompareView(props: { store: AppStore }) {
  const tree = computed(() => buildTraceTree(props.store.rawFacts()));
  const candidates = computed(() =>
    flattenTraceNodes(tree()).filter((node) => node.kind !== "thread"),
  );
  const items = computed(() =>
    candidates().map((node) => ({ id: node.id, label: traceNodeLabel(node) })),
  );
  const leftId = signal<string | null>(null);
  const rightId = signal<string | null>(null);

  effect(() => {
    const list = candidates();
    if (list.length === 0) return;
    const turns = list.filter((node) => node.kind === "turn");
    const llms = list.filter((node) => node.kind === "llm_call");
    const pool = turns.length >= 2 ? turns : llms.length >= 2 ? llms : list;
    const currentLeft = leftId();
    if (!currentLeft || !list.some((node) => node.id === currentLeft)) {
      leftId.set(pool[0]?.id ?? list[0].id);
    }
    const currentRight = rightId();
    if (!currentRight || !list.some((node) => node.id === currentRight)) {
      rightId.set(pool[1]?.id ?? pool[0]?.id ?? list[0].id);
    }
  });

  // ~keep 单条分流收敛：两侧节点查找、指标差异、effort 回退与工具序列摘要统一在此 computed。
  const comparison = computed(() => {
    const list = candidates();
    const left = list.find((node) => node.id === leftId()) ?? null;
    const right = list.find((node) => node.id === rightId()) ?? null;
    if (!left || !right) return null;
    const diff = compareTraceNodes(left, right);
    const leftMetrics = traceMetrics(left);
    const rightMetrics = traceMetrics(right);
    const leftTools = collectToolNames(left);
    const rightTools = collectToolNames(right);
    const summaryParts = [
      `耗时 ${formatDuration(leftMetrics.durationMs ?? 0)} → ${formatDuration(rightMetrics.durationMs ?? 0)}`,
      `费用 ${formatCost(leftMetrics.costMicros)} → ${formatCost(rightMetrics.costMicros)}`,
      `模型 ${leftMetrics.modelId ?? "—"} → ${rightMetrics.modelId ?? "—"}`,
      `effort ${effortText(leftMetrics, null)} → ${effortText(rightMetrics, null)}`,
      `cache ${cacheHitPercent(leftMetrics)}% → ${cacheHitPercent(rightMetrics)}%`,
    ];
    if (diff.differences.some((item) => item.path.includes("prefix_digest"))) {
      summaryParts.push("Prefix 变更");
    }
    const toolsText = `工具调用序列 · A: ${
      leftTools.length > 0 ? leftTools.join(" → ") : "无"
    } · B: ${rightTools.length > 0 ? rightTools.join(" → ") : "无"}`;
    return {
      left,
      right,
      diff,
      leftMetrics,
      rightMetrics,
      summary: summaryParts.join(" · "),
      toolsText,
    };
  });

  const leftHeading = () => {
    const current = comparison();
    if (!current) return "";
    return `A · ${traceNodeLabel(current.left)} · ${
      current.leftMetrics.modelId ?? "未知模型"
    } · cache ${cacheHitPercent(current.leftMetrics)}% · ${formatCost(
      current.leftMetrics.costMicros,
    )}`;
  };
  const rightHeading = () => {
    const current = comparison();
    if (!current) return "";
    return `B · ${traceNodeLabel(current.right)} · ${
      current.rightMetrics.modelId ?? "未知模型"
    } · cache ${cacheHitPercent(current.rightMetrics)}% · ${formatCost(
      current.rightMetrics.costMicros,
    )}`;
  };
  const summaryText = () => comparison()?.summary ?? "";
  const toolsText = () => comparison()?.toolsText ?? "";
  const leftJson = () => {
    const current = comparison();
    return current ? comparableJson(current.left) : "";
  };
  const rightJson = () => {
    const current = comparison();
    return current ? comparableJson(current.right) : "";
  };
  const differenceCount = () => comparison()?.diff.differences.length ?? 0;

  const diffLayout = computed<"split" | "unified">(() =>
    props.store.nav().context.viewportCols >= LAYOUT.wideSplitCols
      ? "split"
      : "unified",
  );

  return (
    <View testID={INSPECT_IDS.view("compare")} class="flex-1 gap-2 p-2">
      <View
        class="flex-row gap-2"
        style={{
          height: Math.min(240, Math.max(120, Math.round(windowSize().height * 0.2))),
        }}
      >
        <View class="flex-1">
          <TreeView
            testID={INSPECT_IDS.compareLeft}
            items={items()}
            selected={leftId()}
            accessibilityLabel="对比左侧节点"
            renderItem={(entry) => (
              <Text
                testID={INSPECT_IDS.compareOption("left", entry.id)}
                class="select-none text-xs text-foreground"
              >
                {`A · ${entry.label}`}
              </Text>
            )}
            onSelectedChange={(id) => leftId.set(id)}
          />
        </View>
        <View class="flex-1">
          <TreeView
            testID={INSPECT_IDS.compareRight}
            items={items()}
            selected={rightId()}
            accessibilityLabel="对比右侧节点"
            renderItem={(entry) => (
              <Text
                testID={INSPECT_IDS.compareOption("right", entry.id)}
                class="select-none text-xs text-foreground"
              >
                {`B · ${entry.label}`}
              </Text>
            )}
            onSelectedChange={(id) => rightId.set(id)}
          />
        </View>
      </View>
      <If
        when={comparison() !== null}
        else={
          <Text
            testID={INSPECT_IDS.compareEmpty}
            class="text-xs text-muted-foreground"
          >
            暂无可对比节点
          </Text>
        }
      >
        {() => (
          <View class="flex-1 gap-1">
            <View class="flex-row gap-2">
              <Text class="flex-1 text-xs font-semibold text-primary">
                {leftHeading()}
              </Text>
              <Text class="flex-1 text-xs font-semibold text-skill">
                {rightHeading()}
              </Text>
            </View>
            <Text
              testID={INSPECT_IDS.compareSummary}
              class="select-text text-xs text-muted-foreground"
            >
              {summaryText()}
            </Text>
            <Text
              testID={INSPECT_IDS.compareTools}
              class="select-text text-xs text-muted-foreground"
            >
              {toolsText()}
            </Text>
            <View class="flex-1">
              <DiffCodeView
                testID={INSPECT_IDS.compareDiff}
                oldValue={leftJson()}
                newValue={rightJson()}
                language="json"
                layout={diffLayout()}
                softWrap
                class="flex-1"
              />
            </View>
            <If when={differenceCount() > 0}>
              {() => (
                <Scroll style={{ maxHeight: 140 }}>
                  <View class="gap-0.5">
                    <Each
                      of={comparison()?.diff.differences ?? []}
                      key="index"
                    >
                      {(difference, index) => (
                        <Text
                          testID={INSPECT_IDS.compareDifference(index())}
                          class="select-text text-xs text-muted-foreground"
                        >
                          {`${difference().path}: ${formatValue(
                            difference().left,
                          )} → ${formatValue(difference().right)}`}
                        </Text>
                      )}
                    </Each>
                  </View>
                </Scroll>
              )}
            </If>
            <If when={differenceCount() === 0}>
              {() => (
                <Text class="text-xs text-muted-foreground">两侧结构一致</Text>
              )}
            </If>
          </View>
        )}
      </If>
    </View>
  );
}
