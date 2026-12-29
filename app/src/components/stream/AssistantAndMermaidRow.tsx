// ~keep
// C2b 助手消息原子行：流式 TextView markdown、思考两态折叠（思考中/已思考均可展开）与心跳、按有序分段原位渲染的 Mermaid 块、截断尾标与单步错误。

import {
  batch,
  cleanup,
  computed,
  effect,
  Image,
  platform,
  signal,
  Text,
  View,
  windowSize,
} from "nsh";
import { canShowDocks } from "../../navigation";
import {
  MERMAID_STREAM_THROTTLE_MS,
  MERMAID_WIDTH_DEBOUNCE_MS,
  mermaidAvailableCols,
  mermaidBaseKey,
  mermaidBlockUiKey,
  mermaidRenderKey,
  segmentAssistantMarkdown,
  type AssistantSegment,
  type MarkdownSegment,
  type MermaidChannel,
  type MermaidSegment,
} from "../../mermaidDocument";
import { injectPeleTheme, peleThemeVars } from "../../mermaid";
import type { AppStore, MermaidRenderState, TranscriptItem } from "../../store";
import { advanceMermaidPeak } from "../../store/mediaAndMermaid";
import { Button, CollapsibleRow, Icon, MarkdownView } from "../../ui";
import { StreamBand } from "./StreamBand";
import { finishReasonOf, formatDuration, formatElapsed } from "./helpers";
import { STREAM_IDS } from "./ids";

const isTerminal = platform.idiom === "terminal";

export const MERMAID_SVG_MIN_HEIGHT_PT = 80;
export const MERMAID_SVG_MAX_HEIGHT_PT = 480;
const MERMAID_SVG_MIN_WIDTH_PT = 240;
const MERMAID_SVG_MAX_WIDTH_PT = 900;
const MERMAID_SVG_WIDTH_RATIO = 0.6;
const MERMAID_SVG_DEFAULT_HEIGHT_PT = 240;

function svgDataUri(svg: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

function svgHeightFor(svg: string, widthBudget: number): number {
  const match = /viewBox="[^"]*\s([0-9.]+)\s+([0-9.]+)"/.exec(svg);
  const vbWidth = Number(match?.[1]);
  const vbHeight = Number(match?.[2]);
  if (!Number.isFinite(vbWidth) || !Number.isFinite(vbHeight) || vbWidth <= 0) {
    return MERMAID_SVG_DEFAULT_HEIGHT_PT;
  }
  return Math.min(
    MERMAID_SVG_MAX_HEIGHT_PT,
    Math.max(MERMAID_SVG_MIN_HEIGHT_PT, Math.round((widthBudget * vbHeight) / vbWidth)),
  );
}

function MermaidDiagram(props: {
  store: AppStore;
  itemId: string;
  block: () => MermaidSegment;
}) {
  const block = computed(() => props.block());
  const uiKey = computed(() => mermaidBlockUiKey(block(), props.itemId));
  const source = computed(() => block().source);
  const openFence = computed(() => block().open);
  const channel = computed<MermaidChannel>(() => (isTerminal ? "ascii" : "svg"));
  const navContext = computed(() => props.store.nav().context);
  const availableWidth = computed(() =>
    mermaidAvailableCols({
      viewportCols: navContext().viewportCols,
      docksVisible: canShowDocks(navContext()),
      leftOpen: navContext().docks.left.open,
      rightOpen: navContext().docks.right.open,
      leftWidth: props.store.dockWidths().left,
      rightWidth: props.store.dockWidths().right,
    }),
  );
  const width = signal(availableWidth());
  // ~keep 终端宽度变化防抖，避免连续 resize 触发多次文本图重排；Web/GUI 的 SVG 不依赖列宽，直接跟随即可。
  effect(() => {
    const next = availableWidth();
    if (!isTerminal) {
      width.set(next);
      return;
    }
    const handle = setTimeout(() => width.set(next), MERMAID_WIDTH_DEBOUNCE_MS);
    return () => clearTimeout(handle);
  });
  const renderKey = computed(() =>
    mermaidRenderKey(source(), width(), channel(), openFence()),
  );
  const currentState = computed(() => props.store.mermaidBlocks()[renderKey()]);
  const lastGood = signal<MermaidRenderState | undefined>(undefined);
  const peakLines = signal(0);
  const peakHeightPt = signal(0);
  const svgWidthBudget = computed(() =>
    Math.min(
      MERMAID_SVG_MAX_WIDTH_PT,
      Math.max(MERMAID_SVG_MIN_WIDTH_PT, windowSize().width * MERMAID_SVG_WIDTH_RATIO),
    ),
  );
  // ~keep 流式期间保留上一有效帧：当前帧缺失或解析失败时回退到最近一次 ready，避免预览闪烁塌陷。
  const displayState = computed<MermaidRenderState | undefined>(() => {
    const current = currentState();
    if (openFence()) {
      if (current?.status === "ready") return current;
      return lastGood();
    }
    if (current && (current.status === "ready" || current.status === "fallback")) {
      return current;
    }
    const latestKey =
      props.store.mermaidLatestReady()[mermaidBaseKey(source(), channel())];
    const latest = latestKey ? props.store.mermaidBlocks()[latestKey] : undefined;
    if (latest && latest.status === "ready") return latest;
    return current;
  });
  type DisplayStatus = "loading" | "streaming" | "ready" | "fallback";
  const displayStatus = computed<DisplayStatus>(() => {
    const current = displayState();
    if (openFence()) return current?.status === "ready" ? "streaming" : "loading";
    if (current?.status === "ready") return "ready";
    if (current?.status === "fallback") return "fallback";
    return "loading";
  });
  const hasRender = computed(
    () => displayStatus() === "ready" || displayStatus() === "streaming",
  );
  effect(() => {
    const current = currentState();
    if (current?.status !== "ready") return;
    lastGood.set(current);
  });
  // ~keep 流式期间峰高只增不减；闭合后重置并直接收敛到精确高度，消除列表抖动。
  effect(() => {
    if (!openFence()) {
      batch(() => {
        peakLines.set(0);
        peakHeightPt.set(0);
      });
      return;
    }
    const ready = currentState()?.status === "ready" ? currentState() : undefined;
    if (!ready) return;
    const next = advanceMermaidPeak(
      { peakLines: peakLines(), peakHeightPt: peakHeightPt() },
      ready.channel === "ascii" ? (ready.lines?.length ?? 0) : 0,
      ready.channel === "svg" ? svgHeightFor(ready.svg ?? "", svgWidthBudget()) : 0,
    );
    batch(() => {
      peakLines.set(next.peakLines);
      peakHeightPt.set(next.peakHeightPt);
    });
  });
  const visibleLines = computed(() => {
    const lines = displayState()?.lines ?? [];
    if (!openFence() || lines.length === 0) return lines;
    const padding = Math.max(0, peakLines() - lines.length);
    if (padding === 0) return lines;
    return [...lines, ...Array.from({ length: padding }, () => "")];
  });
  const svgHeight = computed(() => {
    const exact = svgHeightFor(displayState()?.svg ?? "", svgWidthBudget());
    if (!openFence()) return exact;
    return Math.max(exact, peakHeightPt());
  });
  const themedSvg = computed(() =>
    injectPeleTheme(displayState()?.svg ?? "", peleThemeVars()),
  );
  const title = computed(() => {
    if (openFence()) return "mermaid · 生成中";
    const status = displayStatus();
    if (status === "fallback") return "mermaid · 源码回退 · 解析失败或超出可用宽度";
    if (status === "ready") {
      return isTerminal ? "mermaid · lovely-mermaid Unicode/CJK" : "mermaid · pele 矢量图";
    }
    return "mermaid · 渲染中";
  });
  const bodyKey = computed(() => `mermaid:body:${uiKey()}`);
  const sourceKey = computed(() => `mermaid:source:${uiKey()}`);
  const bodyOverride = computed(() => props.store.expandedItemIds()[bodyKey()]);
  const bodyOpen = computed(() => {
    const override = bodyOverride();
    if (override !== undefined) return override;
    const status = displayStatus();
    return status === "ready" || status === "streaming" || status === "fallback";
  });
  // ~keep 源码视图独立于块展开态，按 sourceHash + ordinal 持久化；live→final 的同一闭合图共享该键。
  const showSource = computed(() => props.store.isItemExpanded(sourceKey()));
  const toggleSource = () => props.store.setItemExpanded(sourceKey(), !showSource());
  const toggleBody = () => props.store.setItemExpanded(bodyKey(), !bodyOpen());

  let lastStreamRenderAt = 0;
  let streamTimer: ReturnType<typeof setTimeout> | null = null;
  cleanup(() => {
    if (streamTimer !== null) {
      clearTimeout(streamTimer);
      streamTimer = null;
    }
  });
  const renderNow = (
    targetSource: string,
    targetWidth: number,
    targetChannel: MermaidChannel,
    open: boolean,
  ) => {
    if (targetSource.trim().length === 0) return;
    props.store.renderMermaid(targetSource, targetWidth, targetChannel, open);
  };
  // ~keep 流式 token 按 100ms 节流（前沿立即渲染 + 尾沿补最新帧），围栏闭合后立即同步渲染精确终态。
  effect(() => {
    const targetSource = source();
    const targetWidth = width();
    const targetChannel = channel();
    const open = openFence();
    if (!open) {
      if (streamTimer !== null) {
        clearTimeout(streamTimer);
        streamTimer = null;
      }
      lastStreamRenderAt = 0;
      renderNow(targetSource, targetWidth, targetChannel, false);
      return;
    }
    const now = Date.now();
    const elapsed = now - lastStreamRenderAt;
    if (elapsed >= MERMAID_STREAM_THROTTLE_MS) {
      lastStreamRenderAt = now;
      renderNow(targetSource, targetWidth, targetChannel, true);
      return;
    }
    if (streamTimer === null) {
      streamTimer = setTimeout(() => {
        streamTimer = null;
        lastStreamRenderAt = Date.now();
        renderNow(source(), width(), channel(), true);
      }, MERMAID_STREAM_THROTTLE_MS - elapsed);
    }
  });

  const content = () => (
    <CollapsibleRow
      triggerTestID={STREAM_IDS.mermaidTrigger(uiKey())}
      open={bodyOpen()}
      title={title()}
      titleTestID={
        displayStatus() === "fallback" ? STREAM_IDS.mermaidFallback(uiKey()) : undefined
      }
      statusIconTestID={STREAM_IDS.mermaidStatusIcon(uiKey())}
      statusIcon={
        openFence() || displayStatus() === "loading"
          ? "running"
          : displayStatus() === "fallback"
            ? "alert"
            : undefined
      }
      statusTone={
        openFence() || displayStatus() === "loading"
          ? "primary"
          : displayStatus() === "fallback"
            ? "warning"
            : "neutral"
      }
      accessibilityLabel={title()}
      onToggle={toggleBody}
    >
      <View class="gap-1.5">
        <If when={hasRender()}>
          {() => (
            <View class="flex-row items-center justify-end">
              <Button
                testID={STREAM_IDS.mermaidToggle(uiKey())}
                label={showSource() ? "查看渲染" : "查看源码"}
                variant="ghost"
                size="sm"
                onPress={toggleSource}
              />
            </View>
          )}
        </If>

        <If when={displayStatus() === "fallback"}>
          {() => (
            <Text
              testID={STREAM_IDS.mermaidSource(uiKey())}
              class="select-text text-xs text-foreground"
            >
              {source()}
            </Text>
          )}
        </If>

        <If when={hasRender()}>
          {() => (
            <View class="gap-1.5">
              <If when={showSource()}>
                {() => (
                  <Text
                    testID={STREAM_IDS.mermaidSource(uiKey())}
                    class="select-text text-xs text-foreground"
                  >
                    {source()}
                  </Text>
                )}
              </If>
              <If when={!showSource() && channel() === "svg"}>
                {() => (
                  <Image
                    testID={STREAM_IDS.mermaidSvg(uiKey())}
                    src={svgDataUri(themedSvg())}
                    accessibilityLabel="Mermaid 图"
                    style={{ width: "100%", height: svgHeight(), objectFit: "contain" }}
                  />
                )}
              </If>
              <If when={!showSource() && channel() === "ascii"}>
                {() => (
                  <Text
                    testID={STREAM_IDS.mermaidAscii(uiKey())}
                    class="select-text text-xs text-foreground"
                  >
                    {visibleLines().join("\n")}
                  </Text>
                )}
              </If>
            </View>
          )}
        </If>

        <If when={displayStatus() === "loading"}>
          {() => (
            <Text
              testID={STREAM_IDS.mermaidSource(uiKey())}
              class="select-text text-xs text-muted-foreground"
            >
              {source()}
            </Text>
          )}
        </If>
      </View>
    </CollapsibleRow>
  );

  return (
    <View class="pl-3">
      <If
        when={displayStatus() === "fallback"}
        else={
          <StreamBand
            testID={STREAM_IDS.mermaid(uiKey())}
            surface="code"
            striped={false}
            tone="neutral"
          >
            {content()}
          </StreamBand>
        }
      >
        {() => (
          <StreamBand
            testID={STREAM_IDS.mermaid(uiKey())}
            surface="code"
            striped
            tone="warning"
          >
            {content()}
          </StreamBand>
        )}
      </If>
    </View>
  );
}function AssistantBlock(props: {
  store: AppStore;
  itemId: string;
  segment: () => AssistantSegment;
  isLive: () => boolean;
}) {
  const current = computed(() => props.segment());
  const kind = computed(() => current().kind);
  const markdown = computed(() => current() as MarkdownSegment);
  const mermaid = computed(() => current() as MermaidSegment);

  return (
    <If
      when={kind() === "markdown"}
      else={<MermaidDiagram store={props.store} itemId={props.itemId} block={mermaid} />}
    >
      {() => (
        <View class="pl-3">
          <MarkdownView
            testID={STREAM_IDS.assistantMarkdown(props.itemId, markdown().ordinal)}
            markdown={markdown().text}
            streaming={props.isLive() && markdown().atEnd}
            classes={{
              root: "text-sm text-foreground",
              code: "text-xs",
              codeBlockCode: "text-xs",
            }}
          />
        </View>
      )}
    </If>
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
  const modelSummary = computed(() => {
    const parts = [modelId().trim(), effort().trim()].filter((part) => part.length > 0);
    return parts.join(" · ");
  });
  const reasoningTitle = computed(() => (isLive() ? "思考中" : "已思考"));
  const reasoningDetail = computed(() =>
    isLive()
      ? undefined
      : reasoningDuration().length > 0
        ? `· 耗时 ${reasoningDuration()}`
        : undefined,
  );
  const heartbeat = computed(() => props.store.taskHeartbeat());
  const finishReason = computed(() => finishReasonOf(props.item().finishReason));
  const isTruncated = computed(() => {
    const reason = finishReason();
    return reason === "length" || reason === "content_filter";
  });
  const segments = computed(() => segmentAssistantMarkdown(props.item().id, text()));
  const isError = computed(() => Boolean(props.item().isError));

  return (
    <View
      testID={STREAM_IDS.assistantRow(props.item().id)}
      class={`gap-1 ${isTerminal ? "" : "border-l border-border pl-3"}`}
    >
      {/* ~keep 主回复头仅保留品牌图标与模型/effort；无障碍名保留品牌供读屏识别。 */}
      <View class="flex-row items-center gap-1.5">
        <Icon name="brand" tone="primary" size="md" accessibilityLabel="XYlitol" />
        <If when={modelSummary().length > 0}>
          {() => (
            <Text
              class="select-none text-xs text-muted-foreground"
              style={{ numberOfLines: 1 }}
            >
              {modelSummary()}
            </Text>
          )}
        </If>
      </View>

      {/* ~keep 思考两态共用普通步骤背景块与同一折叠结构，仅标题/状态/耗时区分，展开态不加语义竖条。 */}
      <If when={reasoning().length > 0}>
        {() => (
          <StreamBand
            testID={
              isLive()
                ? STREAM_IDS.reasoningLive(props.item().id)
                : STREAM_IDS.reasoning(props.item().id)
            }
            surface="code"
          >
            <CollapsibleRow
              triggerTestID={
                isLive()
                  ? STREAM_IDS.reasoningLiveTrigger(props.item().id)
                  : STREAM_IDS.reasoningTrigger(props.item().id)
              }
              open={reasoningOpen()}
              title={reasoningTitle()}
              detail={reasoningDetail()}
              statusIcon={isLive() ? "running" : undefined}
              statusTone={isLive() ? "primary" : "neutral"}
              accessibilityLabel={reasoningTitle()}
              onToggle={() => props.store.toggleItemExpanded(reasoningKey())}
            >
              <Text
                testID={isLive() ? STREAM_IDS.reasoningLiveBody(props.item().id) : undefined}
                class="select-text text-xs text-muted-foreground"
              >
                {reasoning()}
              </Text>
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

      <If when={!isError()}>
        {() => (
          <Each of={segments()} key={(segment) => segment.id}>
            {(segment) => (
              <AssistantBlock
                store={props.store}
                itemId={props.item().id}
                segment={segment}
                isLive={isLive}
              />
            )}
          </Each>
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
