// ~keep
// C2b 助手消息原子行：流式 TextView markdown、历史思考折叠与心跳、Mermaid ASCII/降级、截断尾标与单步错误。

import { computed, effect, platform, Text, View, windowSize } from "nsh";
import { TextView } from "nsh/base";
import type { AppStore, TranscriptItem } from "../../store";
import { Button, CollapsibleRow, FacetSurface, Icon, colsFromPoints } from "../../ui";
import { finishReasonOf, formatDuration, formatElapsed } from "./helpers";
import { STREAM_IDS } from "./ids";

export interface MermaidBlock {
  id: string;
  index: number;
  source: string;
}

function mermaidFenceRegex(): RegExp {
  return /```mermaid[^\n]*\n([\s\S]*?)```/g;
}

function decodeMermaidEntities(source: string): string {
  return source
    .replace(/&#x([0-9a-f]+);/gi, (_, hex: string) =>
      String.fromCodePoint(Number.parseInt(hex, 16)),
    )
    .replace(/&#(\d+);/g, (_, dec: string) =>
      String.fromCodePoint(Number.parseInt(dec, 10)),
    )
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

export function extractMermaidBlocks(itemId: string, text: string): MermaidBlock[] {
  const blocks: MermaidBlock[] = [];
  const pattern = mermaidFenceRegex();
  let match = pattern.exec(text);
  while (match) {
    const source = decodeMermaidEntities((match[1] ?? "").trimEnd());
    if (source.trim().length > 0) {
      blocks.push({ id: `${itemId}:mermaid:${blocks.length}`, index: blocks.length, source });
    }
    match = pattern.exec(text);
  }
  return blocks;
}

export function stripMermaidBlocks(text: string): string {
  return text.replace(mermaidFenceRegex(), "").replace(/\n{3,}/g, "\n\n").trim();
}

function MermaidDiagram(props: {
  store: AppStore;
  block: () => MermaidBlock;
}) {
  const cacheKey = computed(() => props.block().id);
  const source = computed(() => props.block().source);
  const width = computed(() => Math.max(20, colsFromPoints(windowSize().width) - 4));
  const state = computed(() => props.store.mermaidBlocks()[cacheKey()]);
  const status = computed(() => state()?.status ?? "loading");

  effect(() => {
    const key = cacheKey();
    const current = props.store.mermaidBlocks()[key];
    const targetWidth = width();
    if (current && current.source === source() && current.width === targetWidth) return;
    void props.store.renderMermaid(source(), targetWidth, key);
  });

  return (
    <FacetSurface
      testID={STREAM_IDS.mermaid(cacheKey())}
      tone={status() === "fallback" ? "warning" : "primary"}
      elevation="well"
    >
      <View class="flex-row items-center justify-between gap-2">
        <Text class="select-none text-xs font-semibold text-foreground">mermaid</Text>
        <Text class="select-none text-xs text-muted-foreground">
          {status() === "ready"
            ? "ASCII"
            : status() === "fallback"
              ? "降级源码"
              : "渲染中"}
        </Text>
      </View>
      <If when={status() === "ready"}>
        {() => (
          <Text
            testID={STREAM_IDS.mermaidAscii(cacheKey())}
            class="select-text text-xs text-foreground"
          >
            {(state()?.lines ?? []).join("\n")}
          </Text>
        )}
      </If>
      <If when={status() === "fallback"}>
        {() => (
          <View class="gap-1">
            <Text
              testID={STREAM_IDS.mermaidFallback(cacheKey())}
              class="select-none text-xs text-warning"
            >
              图表超出可用宽度或无法解析，已降级为源码
            </Text>
            <Text class="select-text text-xs text-muted-foreground">{source()}</Text>
          </View>
        )}
      </If>
    </FacetSurface>
  );
}

export function AssistantAndMermaidRow(props: {
  store: AppStore;
  item: () => TranscriptItem;
}) {
  const isTerminal = platform.idiom === "terminal";
  const isLive = computed(() => props.item().id === "stream:live");
  const text = computed(() => props.item().text ?? "");
  const reasoning = computed(() => props.item().reasoningText ?? "");
  const reasoningKey = computed(() => `reasoning:${props.item().id}`);
  const reasoningOpen = computed(() => props.store.isItemExpanded(reasoningKey()));
  const reasoningDuration = computed(() => formatDuration(props.item().reasoningDurationMs));
  const modelId = computed(() => props.item().modelId ?? "");
  const effort = computed(() => props.item().reasoningEffort ?? "");
  const heartbeat = computed(() => props.store.taskHeartbeat());
  const finishReason = computed(() => finishReasonOf(props.item().finishReason));
  const isTruncated = computed(() => {
    const reason = finishReason();
    return reason === "length" || reason === "content_filter";
  });
  const blocks = computed(() => extractMermaidBlocks(props.item().id, text()));
  const markdown = computed(() => stripMermaidBlocks(text()));
  const isError = computed(() => Boolean(props.item().isError));

  return (
    <View testID={STREAM_IDS.assistantRow(props.item().id)} class="gap-1">
      <View class="flex-row items-center gap-1.5">
        <Icon name="brand" tone="primary" size="xs" />
        <Text class="select-none text-xs font-semibold text-foreground">XYlitol</Text>
        <If when={modelId().length > 0}>
          {() => (
            <Text class="select-none text-xs text-muted-foreground">{modelId()}</Text>
          )}
        </If>
        <If when={effort().length > 0}>
          {() => (
            <Text class="select-none text-xs text-skill">{`effort: ${effort()}`}</Text>
          )}
        </If>
      </View>

      <If when={isLive() && reasoning().length > 0}>
        {() => (
          <View
            testID={STREAM_IDS.reasoningLive(props.item().id)}
            class="gap-0 pl-3"
          >
            <View class="flex-row items-center gap-1.5">
              <Icon name="running" tone="primary" size="xs" />
              <Text class="select-none text-xs font-semibold text-primary">思考中</Text>
              <Text class="select-none text-xs text-muted-foreground">
                推理内容完成后可展开查看
              </Text>
            </View>
          </View>
        )}
      </If>

      <If when={!isLive() && reasoning().length > 0}>
        {() => (
          <CollapsibleRow
            testID={STREAM_IDS.reasoning(props.item().id)}
            triggerTestID={STREAM_IDS.reasoningTrigger(props.item().id)}
            open={reasoningOpen()}
            title="思考过程"
            detail={reasoningDuration().length > 0 ? `· 耗时 ${reasoningDuration()}` : undefined}
            accessibilityLabel="思考过程"
            onToggle={() => props.store.toggleItemExpanded(reasoningKey())}
          >
            <Text class="select-text text-xs text-muted-foreground">{reasoning()}</Text>
          </CollapsibleRow>
        )}
      </If>

      <If when={isLive() && Boolean(heartbeat())}>
        {() => (
          <View testID={STREAM_IDS.taskHeartbeat} class="flex-row items-center gap-1.5 pl-3">
            <Icon name="running" tone="primary" size="xs" />
            <Text class="select-none text-xs text-muted-foreground">
              {`${heartbeat()?.phase ?? ""} · ${formatElapsed(heartbeat()?.elapsed_ms)}`}
            </Text>
          </View>
        )}
      </If>

      <If when={!isError() && markdown().trim().length > 0}>
        {() => (
          <View class="pl-3">
            <TextView
              testID={STREAM_IDS.assistantMarkdown(props.item().id)}
              markdown={markdown()}
              options={{ streaming: isLive() }}
              selectable
              classes={{
                root: "text-sm text-foreground",
                code: "text-xs",
                codeBlock: "bg-surface-code",
                codeBlockCode: "text-xs",
              }}
            />
          </View>
        )}
      </If>

      <If when={blocks().length > 0}>
        {() => (
          <View class="gap-2 pl-3">
            <Each of={blocks()} key={(block) => block.id}>
              {(block) => (
                <MermaidDiagram store={props.store} block={block} />
              )}
            </Each>
          </View>
        )}
      </If>

      <If when={isTruncated()}>
        {() => (
          <View
            testID={STREAM_IDS.truncationTail(props.item().id)}
            class="flex-row items-center justify-between gap-2 rounded-(--radius) bg-muted px-2 py-1"
          >
            <View class="flex-row items-center gap-1.5">
              <Icon name="alert" tone="warning" size="xs" />
              <Text class="select-none text-xs text-warning">
                {finishReason() === "content_filter"
                  ? "输出被内容策略截断，回复可能不完整"
                  : "输出已达上限，回复可能不完整"}
              </Text>
            </View>
            <Button
              testID={STREAM_IDS.continueGeneration(props.item().id)}
              label="继续生成"
              variant="secondary"
              disabled={props.store.isReadOnly()}
              onPress={() => props.store.submit("继续生成")}
            />
          </View>
        )}
      </If>

      <If when={isError()}>
        {() => (
          <View
            testID={STREAM_IDS.assistantError(props.item().id)}
            class="flex-row items-center justify-between gap-2 border-l-2 border-destructive bg-muted px-2 py-1"
          >
            <Text class="select-text text-xs text-destructive">
              {`模型调用失败：${text()}`}
            </Text>
            <Button
              testID={STREAM_IDS.retryStep(props.item().id)}
              label="重试本步"
              variant="secondary"
              disabled={props.store.isReadOnly()}
              onPress={() => props.store.submit("重试本步")}
            />
          </View>
        )}
      </If>
    </View>
  );
}
