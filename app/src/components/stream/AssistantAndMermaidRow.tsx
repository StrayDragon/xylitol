// ~keep
// C2b 助手消息原子行：流式 TextView markdown、思考两态折叠（思考中/已思考均可展开）与心跳、Mermaid 整条消息封口门控与渲染/源码切换、截断尾标与单步错误。

import { computed, effect, Image, platform, Text, View, windowSize } from "nsh";
import { TextView } from "nsh/base";
import type { AppStore, TranscriptItem } from "../../store";
import { Button, CollapsibleRow, Icon, colsFromPoints } from "../../ui";
import { StreamBand } from "./StreamBand";
import { finishReasonOf, formatDuration, formatElapsed } from "./helpers";
import { STREAM_IDS } from "./ids";

export interface MermaidBlock {
  id: string;
  index: number;
  source: string;
}

const isTerminal = platform.idiom === "terminal";

function svgDataUri(svg: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

interface FenceScan {
  // ~keep open=消息末尾仍有未闭合围栏；lang=该围栏信息串；openStart=围栏起始行偏移；body=围栏内已流出源码。
  open: boolean;
  lang: string;
  openStart: number;
  body: string;
  mermaid: Array<{ source: string; start: number; end: number }>;
}

interface FenceOpen {
  char: string;
  len: number;
  lang: string;
  start: number;
  contentStart: number;
}

function fenceOpening(line: string): { char: string; len: number; info: string; body: string } | null {
  let index = 0;
  let columns = 0;
  while (index < line.length && (line[index] === " " || line[index] === "\t")) {
    columns += line[index] === "\t" ? 4 : 1;
    index += 1;
    if (columns > 3) return null;
  }
  const match = /^(`{3,}|~{3,})(.*)$/.exec(line.slice(index));
  if (!match) return null;
  return {
    char: match[1][0],
    len: match[1].length,
    info: match[2].trim(),
    body: line.slice(index),
  };
}

// ~keep CommonMark 式围栏扫描：封口须同种标记、长度不短于开启且无信息串；仅用于整条消息全闭合门控。
function scanFences(text: string): FenceScan {
  let open: FenceOpen | null = null;
  const mermaid: Array<{ source: string; start: number; end: number }> = [];
  let offset = 0;
  for (const raw of text.split("\n")) {
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    const fence = fenceOpening(line);
    if (!open) {
      if (fence) {
        open = {
          char: fence.char,
          len: fence.len,
          lang: fence.info,
          start: offset,
          contentStart: offset + raw.length + 1,
        };
      }
    } else if (fence) {
      const closing = fence.body.slice(open.len).trim();
      if (
        fence.char === open.char &&
        fence.len >= open.len &&
        closing.length === 0
      ) {
        if (open.lang.toLowerCase().startsWith("mermaid")) {
          mermaid.push({
            source: decodeMermaidEntities(text.slice(open.contentStart, offset).trimEnd()),
            start: open.start,
            end: offset + raw.length,
          });
        }
        open = null;
      }
    }
    offset += raw.length + 1;
  }
  if (!open) {
    return { open: false, lang: "", openStart: -1, body: "", mermaid };
  }
  return {
    open: true,
    lang: open.lang,
    openStart: open.start,
    body: text.slice(Math.max(open.start, 0)),
    mermaid,
  };
}

export function hasUnclosedFence(text: string): boolean {
  return scanFences(text).open;
}

// ~keep 未闭合围栏是 mermaid 时返回 { 围栏前正文, 未封口源码 }，供等待封口态展示。
export function pendingMermaidFence(text: string): { before: string; body: string } | null {
  const scan = scanFences(text);
  if (!scan.open || !scan.lang.toLowerCase().startsWith("mermaid")) return null;
  return {
    before: text.slice(0, Math.max(scan.openStart, 0)),
    body: scan.body,
  };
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
  const scan = scanFences(text);
  if (scan.open) return [];
  return scan.mermaid
    .filter((block) => block.source.trim().length > 0)
    .map((block, index) => ({
      id: `${itemId}:mermaid:${index}`,
      index,
      source: block.source,
    }));
}

export function stripMermaidBlocks(text: string): string {
  const scan = scanFences(text);
  if (scan.open || scan.mermaid.length === 0) {
    return scan.open ? text : text.replace(/\n{3,}/g, "\n\n").trim();
  }
  let output = "";
  let cursor = 0;
  for (const block of scan.mermaid) {
    output += text.slice(cursor, block.start);
    cursor = block.end;
  }
  output += text.slice(cursor);
  return output.replace(/\n{3,}/g, "\n\n").trim();
}

function MermaidDiagram(props: {
  store: AppStore;
  block: () => MermaidBlock;
}) {
  const cacheKey = computed(() => props.block().id);
  const source = computed(() => props.block().source);
  const sourceKey = computed(() => `mermaid:${cacheKey()}`);
  const showSource = computed(() => props.store.isItemExpanded(sourceKey()));
  const width = computed(() => Math.max(20, colsFromPoints(windowSize().width) - 4));
  const state = computed(() => props.store.mermaidBlocks()[cacheKey()]);
  const status = computed(() => state()?.status ?? "loading");
  const hasSvg = computed(() => !isTerminal && Boolean(state()?.svg));
  const renderLabel = computed(() =>
    showSource()
      ? "源码视图"
      : hasSvg()
        ? "矢量图"
        : "merman Unicode/CJK",
  );

  effect(() => {
    const key = cacheKey();
    const current = props.store.mermaidBlocks()[key];
    const targetWidth = width();
    if (current && current.source === source() && current.width === targetWidth) return;
    void props.store.renderMermaid(source(), targetWidth, key);
  });

  // ~keep 渲染/源码切换态按稳定 id 存 Store（expandedItemIds 命中=源码视图），避免虚拟列表行回收丢失视图。
  return (
    <If
      when={status() === "fallback"}
      else={
        <StreamBand testID={STREAM_IDS.mermaid(cacheKey())} surface="code">
          <View class="flex-row items-center justify-between gap-2">
            <Text class="select-none text-xs font-semibold text-foreground">
              {`mermaid · ${renderLabel()}`}
            </Text>
            <Button
              testID={STREAM_IDS.mermaidToggle(cacheKey())}
              label={showSource() ? "查看渲染" : "查看源码"}
              variant="ghost"
              size="sm"
              onPress={() => props.store.toggleItemExpanded(sourceKey())}
            />
          </View>
          <If when={status() === "ready" && !showSource() && hasSvg()}>
            {() => (
              <Image
                testID={STREAM_IDS.mermaidSvg(cacheKey())}
                src={svgDataUri(state()?.svg ?? "")}
                accessibilityLabel="Mermaid 图"
                style={{ width: "100%", height: 240, objectFit: "contain" }}
              />
            )}
          </If>
          <If when={status() === "ready" && !showSource() && !hasSvg()}>
            {() => (
              <Text
                testID={STREAM_IDS.mermaidAscii(cacheKey())}
                class="select-text text-xs text-foreground"
              >
                {(state()?.lines ?? []).join("\n")}
              </Text>
            )}
          </If>
          <If when={showSource()}>
            {() => (
              <Text
                testID={STREAM_IDS.mermaidSource(cacheKey())}
                class="select-text text-xs text-foreground"
              >
                {source()}
              </Text>
            )}
          </If>
          <If when={status() === "loading" && !showSource()}>
            {() => (
              <Text class="select-none text-xs text-muted-foreground">渲染中</Text>
            )}
          </If>
        </StreamBand>
      }
    >
      {() => (
        <StreamBand
          testID={STREAM_IDS.mermaid(cacheKey())}
          striped
          tone="warning"
          surface="code"
        >
          <View class="flex-row items-center justify-between gap-2">
            <Text class="select-none text-xs font-semibold text-foreground">
              mermaid · 源码回退
            </Text>
            <Text
              testID={STREAM_IDS.mermaidFallback(cacheKey())}
              class="select-none text-xs text-warning"
            >
              解析失败或超出可用宽度
            </Text>
          </View>
          <Text
            testID={STREAM_IDS.mermaidSource(cacheKey())}
            class="select-text text-xs text-foreground"
          >
            {source()}
          </Text>
        </StreamBand>
      )}
    </If>
  );
}

export function AssistantAndMermaidRow(props: {
  store: AppStore;
  item: () => TranscriptItem;
}) {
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
  // ~keep 全闭合门控：消息内仍有未闭合围栏时不渲染任何 Mermaid 图，正文保留源码显示。
  const pendingFence = computed(() => pendingMermaidFence(text()));
  const gatedBlocks = computed(() =>
    hasUnclosedFence(text()) ? [] : extractMermaidBlocks(props.item().id, text()),
  );
  const markdown = computed(() => {
    if (hasUnclosedFence(text())) {
      return pendingFence() ? pendingFence()?.before ?? "" : text();
    }
    return stripMermaidBlocks(text());
  });
  const isError = computed(() => Boolean(props.item().isError));

  return (
    <View testID={STREAM_IDS.assistantRow(props.item().id)} class="gap-1">
      {/* ~keep 主回复头部仅品牌图标 + 次要模型/effort；无障碍名保留品牌供读屏识别。 */}
      <View class="flex-row items-center gap-1.5">
        <Icon name="brand" tone="primary" size="xs" accessibilityLabel="XYlitol" />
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
          <StreamBand
            testID={STREAM_IDS.reasoningLive(props.item().id)}
            striped={reasoningOpen()}
            tone="primary"
          >
            <CollapsibleRow
              triggerTestID={STREAM_IDS.reasoningLiveTrigger(props.item().id)}
              open={reasoningOpen()}
              title="思考中"
              statusIcon="running"
              statusTone="primary"
              accessibilityLabel="思考中"
              onToggle={() => props.store.toggleItemExpanded(reasoningKey())}
            >
              <Text
                testID={STREAM_IDS.reasoningLiveBody(props.item().id)}
                class="select-text text-xs text-muted-foreground"
              >
                {reasoning()}
              </Text>
            </CollapsibleRow>
          </StreamBand>
        )}
      </If>

      <If when={!isLive() && reasoning().length > 0}>
        {() => (
          <StreamBand
            testID={STREAM_IDS.reasoning(props.item().id)}
            striped={reasoningOpen()}
            tone="neutral"
          >
            <CollapsibleRow
              triggerTestID={STREAM_IDS.reasoningTrigger(props.item().id)}
              open={reasoningOpen()}
              title="已思考"
              detail={reasoningDuration().length > 0 ? `· 耗时 ${reasoningDuration()}` : undefined}
              accessibilityLabel="已思考"
              onToggle={() => props.store.toggleItemExpanded(reasoningKey())}
            >
              <Text class="select-text text-xs text-muted-foreground">{reasoning()}</Text>
            </CollapsibleRow>
          </StreamBand>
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

      <If when={gatedBlocks().length > 0}>
        {() => (
          <View class="gap-2 pl-3">
            <Each of={gatedBlocks()} key={(block) => block.id}>
              {(block) => (
                <MermaidDiagram store={props.store} block={block} />
              )}
            </Each>
          </View>
        )}
      </If>

      <If when={pendingFence() !== null}>
        {() => (
          <StreamBand testID={STREAM_IDS.mermaidPending(props.item().id)} surface="code">
            <View class="flex-row items-center justify-between gap-2">
              <Text class="select-none text-xs font-semibold text-foreground">
                mermaid · 围栏流式输入中
              </Text>
              <Text class="select-none text-xs text-muted-foreground">
                等待围栏闭合 · 暂不渲染
              </Text>
            </View>
            <Text
              testID={STREAM_IDS.mermaidSource(props.item().id)}
              class="select-text text-xs text-muted-foreground"
            >
              {pendingFence()?.body ?? ""}
            </Text>
          </StreamBand>
        )}
      </If>

      <If when={isTruncated()}>
        {() => (
          <StreamBand
            testID={STREAM_IDS.truncationTail(props.item().id)}
            striped
            tone="warning"
          >
            <View class="flex-row items-center justify-between gap-2">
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
          </StreamBand>
        )}
      </If>

      <If when={isError()}>
        {() => (
          <StreamBand
            testID={STREAM_IDS.assistantError(props.item().id)}
            striped
            tone="danger"
          >
            <View class="flex-row items-center justify-between gap-2">
              <Text class="select-text flex-1 text-xs text-destructive">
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
          </StreamBand>
        )}
      </If>
    </View>
  );
}
