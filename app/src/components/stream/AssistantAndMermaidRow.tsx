// ~keep
// C2b 助手消息原子行：流式 TextView markdown、思考两态折叠（思考中/已思考均可展开）与心跳、按有序分段原位渲染的 Mermaid 块、截断尾标与单步错误。

import { computed, effect, Image, platform, signal, Text, View, windowSize } from "nsh";
import { canShowDocks } from "../../navigation";
import {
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
import type { AppStore, MermaidRenderState, TranscriptItem } from "../../store";
import { Button, CollapsibleRow, Icon, MarkdownView } from "../../ui";
import { StreamBand } from "./StreamBand";
import { finishReasonOf, formatDuration, formatElapsed } from "./helpers";
import { STREAM_IDS } from "./ids";

const isTerminal = platform.idiom === "terminal";

function svgDataUri(svg: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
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
    const handle = setTimeout(() => width.set(next), 120);
    return () => clearTimeout(handle);
  });
  const renderKey = computed(() => mermaidRenderKey(source(), width(), channel()));
  const currentState = computed(() => props.store.mermaidBlocks()[renderKey()]);
  // ~keep 宽度重算期间优先展示当前键，缺失或加载中则沿用最近就绪的旧图；新结果失败时当前 fallback 覆盖旧图。
  const displayState = computed<MermaidRenderState | undefined>(() => {
    if (openFence()) return undefined;
    const current = currentState();
    if (current && (current.status === "ready" || current.status === "fallback")) {
      return current;
    }
    const latestKey =
      props.store.mermaidLatestReady()[mermaidBaseKey(source(), channel())];
    const latest = latestKey ? props.store.mermaidBlocks()[latestKey] : undefined;
    if (latest && latest.status === "ready") return latest;
    return current;
  });
  const displayStatus = computed(() => displayState()?.status ?? "loading");
  const svgHeight = computed(() => {
    const svg = displayState()?.svg ?? "";
    const match = /viewBox="[^"]*\s([0-9.]+)\s+([0-9.]+)"/.exec(svg);
    const vbWidth = Number(match?.[1]);
    const vbHeight = Number(match?.[2]);
    if (!Number.isFinite(vbWidth) || !Number.isFinite(vbHeight) || vbWidth <= 0) {
      return 240;
    }
    const available = Math.min(900, Math.max(240, windowSize().width * 0.6));
    return Math.min(480, Math.max(80, Math.round((available * vbHeight) / vbWidth)));
  });
  const title = computed(() => {
    if (openFence()) return "mermaid · 生成中";
    const status = displayStatus();
    if (status === "fallback") return "mermaid · 源码回退";
    if (status === "ready") {
      return isTerminal ? "mermaid · merman Unicode/CJK" : "mermaid · 矢量图";
    }
    return "mermaid · 渲染中";
  });
  const bodyKey = computed(() => `mermaid:body:${uiKey()}`);
  const sourceKey = computed(() => `mermaid:source:${uiKey()}`);
  const bodyOverride = computed(() => props.store.expandedItemIds()[bodyKey()]);
  const bodyOpen = computed(() => {
    const override = bodyOverride();
    if (override !== undefined) return override;
    return displayStatus() === "ready" || displayStatus() === "fallback";
  });
  // ~keep 源码视图独立于块展开态，按 sourceHash + ordinal 持久化；live→final 的同一闭合图共享该键。
  const showSource = computed(() => props.store.isItemExpanded(sourceKey()));
  const toggleSource = () => props.store.setItemExpanded(sourceKey(), !showSource());
  const toggleBody = () => props.store.setItemExpanded(bodyKey(), !bodyOpen());

  effect(() => {
    if (openFence()) return;
    const targetSource = source();
    const targetWidth = width();
    const targetChannel = channel();
    const key = mermaidRenderKey(targetSource, targetWidth, targetChannel);
    if (props.store.mermaidBlocks()[key]) return;
    void props.store
      .renderMermaid(targetSource, targetWidth, targetChannel)
      .catch(() => undefined);
  });

  return (
    <View class="pl-3">
      <StreamBand
        testID={STREAM_IDS.mermaid(uiKey())}
        surface="code"
        striped={displayStatus() === "fallback"}
        tone={displayStatus() === "fallback" ? "warning" : "neutral"}
      >
        <CollapsibleRow
          triggerTestID={STREAM_IDS.mermaidTrigger(uiKey())}
          open={bodyOpen()}
          title={title()}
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
            <If when={displayStatus() === "ready"}>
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
                <View class="gap-1.5">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="alert" tone="warning" size="xs" />
                    <Text
                      testID={STREAM_IDS.mermaidFallback(uiKey())}
                      class="select-none text-xs text-warning"
                    >
                      解析失败或超出可用宽度
                    </Text>
                  </View>
                  <Text
                    testID={STREAM_IDS.mermaidSource(uiKey())}
                    class="select-text text-xs text-foreground"
                  >
                    {source()}
                  </Text>
                </View>
              )}
            </If>

            <If when={displayStatus() === "ready"}>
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
                        src={svgDataUri(displayState()?.svg ?? "")}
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
                        {(displayState()?.lines ?? []).join("\n")}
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
      </StreamBand>
    </View>
  );
}

function AssistantBlock(props: {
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
