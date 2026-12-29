// ~keep
// Inspect · 轨迹与变更：左侧应用侧过滤重建 <Tree flex-1>，右侧原生 <DiffView indicators="classic"> 按视口宽度分流 split/unified。

import { computed, effect, Scroll, signal, Text, View } from "nsh";
import { DiffView, TextView } from "nsh/base";
import { buildTraceTree, type TraceNode } from "../../selectors";
import type { AppStore } from "../../store";
import { Input, LAYOUT, TreeView } from "../../ui";
import { INSPECT_IDS } from "./ids";
import { CompactionInspect } from "./CompactionInspect";
import {
  collectFolderIds,
  filterTraceTree,
  flattenTraceNodes,
  formatCost,
  formatDuration,
  traceDiffModel,
  traceMetrics,
} from "./trace";

function firstSelectableNode(root: TraceNode): TraceNode | null {
  if (root.children.length === 0) return null;
  const rows = flattenTraceNodes(root);
  return (
    rows.find((node) => node.kind === "tool_call") ??
    rows.find((node) => node.kind === "llm_call") ??
    rows.find((node) => node.kind === "turn") ??
    rows.find((node) => node.id !== root.id) ??
    null
  );
}

export function TraceAndDiffView(props: { store: AppStore }) {
  const tree = computed(() => buildTraceTree(props.store.rawFacts()));
  const filter = signal("");
  const expanded = signal<string[]>([]);
  const selectedId = signal<string | null>(null);
  const knownFolders = new Set<string>();

  // ~keep 新出现的目录节点自动展开，用户手动收起后的状态保持在 expanded 中不再强制覆盖。
  effect(() => {
    const folders = collectFolderIds(tree());
    const current = expanded();
    const next = current.slice();
    let changed = false;
    for (const id of folders) {
      if (!knownFolders.has(id)) {
        knownFolders.add(id);
        next.push(id);
        changed = true;
      }
    }
    if (changed) expanded.set(next);
  });

  effect(() => {
    if (selectedId() !== null) return;
    const node = firstSelectableNode(tree());
    if (node) selectedId.set(node.id);
  });

  const items = computed(() => filterTraceTree(tree(), filter()));

  const visibleIds = computed(() => {
    const ids = new Set<string>();
    const walk = (rows: ReturnType<typeof filterTraceTree>) => {
      for (const row of rows) {
        ids.add(row.id);
        if (row.children) walk(row.children);
      }
    };
    walk(items());
    return ids;
  });

  effect(() => {
    const visible = visibleIds();
    const current = selectedId();
    if (current && visible.has(current)) return;
    // ~keep 树或过滤结果变化使旧节点消失时重置选中，避免右侧残留已不可见的旧详情。
    const root = tree();
    const candidates = flattenTraceNodes(root).filter(
      (node) => node.id !== root.id && visible.has(node.id),
    );
    const next =
      candidates.find((node) => node.kind === "tool_call") ??
      candidates.find((node) => node.kind === "llm_call") ??
      candidates.find((node) => node.kind === "turn") ??
      candidates[0];
    selectedId.set(next?.id ?? null);
  });

  const selectedNode = computed(() => {
    const id = selectedId();
    if (!id) return null;
    return flattenTraceNodes(tree()).find((node) => node.id === id) ?? null;
  });

  // ~keep 单条分流收敛：节点 kind → diff 投影、指标摘要与标题全部在此 computed 内一次完成。
  const detail = computed(() => {
    const node = selectedNode();
    if (!node) return null;
    const own = traceMetrics(node);
    const hasOwnMetrics =
      own.modelId !== null ||
      own.durationMs !== null ||
      own.inputTokens + own.outputTokens > 0 ||
      own.costMicros > 0;
    const metrics = hasOwnMetrics ? own : traceMetrics(tree());
    const diff = traceDiffModel(node);
    const summaryParts: string[] = [
      `耗时 ${
        metrics.durationMs !== null ? formatDuration(metrics.durationMs) : "—"
      }`,
      `tokens ${metrics.inputTokens + metrics.outputTokens}`,
      `费用 ${formatCost(metrics.costMicros)}`,
    ];
    return {
      title: diff.title,
      language: diff.language,
      oldValue: diff.oldValue,
      newValue: diff.newValue,
      summary: summaryParts.join(" · "),
    };
  });

  const detailTitle = () => detail()?.title ?? "";
  const detailLanguage = () => detail()?.language ?? "text";
  const detailOldValue = () => detail()?.oldValue ?? "";
  const detailNewValue = () => detail()?.newValue ?? "";
  const detailSummary = () => detail()?.summary ?? "";
  const addOnlyMarkdown = () =>
    `\`\`\`${detailLanguage()}\n${detailNewValue()}\n\`\`\``;

  const diffLayout = computed<"split" | "unified">(() =>
    props.store.nav().context.viewportCols >= LAYOUT.wideSplitCols
      ? "split"
      : "unified",
  );

  return (
    <View
      testID={INSPECT_IDS.view("traceAndDiff")}
      class="flex-1 flex-col gap-2 p-2"
    >
      <CompactionInspect store={props.store} />
      <View class="flex-1 min-h-0 flex-row gap-2">
      <View class="min-w-0 min-h-0 flex-col gap-1" style={{ flexGrow: 1, flexBasis: 0 }}>
        <Input
          testID={INSPECT_IDS.traceFilter}
          value={filter()}
          placeholder="过滤轨迹节点"
          onChange={({ value }) => filter.set(value)}
        />
        <TreeView
          testID={INSPECT_IDS.traceTree}
          items={items()}
          selected={selectedId()}
          expanded={expanded()}
          accessibilityLabel="执行轨迹树"
          empty={
            <Text
              testID={INSPECT_IDS.traceEmpty}
              class="text-xs text-muted-foreground"
            >
              暂无轨迹节点
            </Text>
          }
          onSelectedChange={(id) => selectedId.set(id)}
          onExpandedChange={(ids) => expanded.set(ids)}
        />
      </View>
      <View
        class="min-w-0 min-h-0 flex-col gap-1 border-l border-border pl-2"
        style={{ flexGrow: 2, flexBasis: 0 }}
      >
        <If
          when={detail() !== null}
          else={
            <Text
              testID={INSPECT_IDS.traceDetailEmpty}
              class="text-xs text-muted-foreground"
            >
              选择左侧节点查看差异
            </Text>
          }
        >
          {() => (
            <View class="flex-1 gap-1">
              <View class="flex-row items-center justify-between gap-2">
                <Text
                  testID={INSPECT_IDS.traceDetailTitle}
                  class="text-xs font-semibold text-foreground"
                >
                  {detailTitle()}
                </Text>
                <Text
                  testID={INSPECT_IDS.traceSummary}
                  class="text-xs text-muted-foreground"
                >
                  {detailSummary()}
                </Text>
              </View>
              <View class="flex-1">
                <If
                  when={detailOldValue().length > 0}
                  else={
                    <Scroll class="flex-1">
                      <TextView
                        markdown={addOnlyMarkdown()}
                        selectable
                        class="text-xs text-foreground"
                      />
                    </Scroll>
                  }
                >
                  {() => (
                    <DiffView
                      testID={INSPECT_IDS.traceDiff}
                      oldValue={detailOldValue()}
                      newValue={detailNewValue()}
                      language={detailLanguage()}
                      layout={diffLayout()}
                      indicators="classic"
                      softWrap
                      class="flex-1"
                    />
                  )}
                </If>
              </View>
            </View>
          )}
        </If>
      </View>
      </View>
    </View>
  );
}
