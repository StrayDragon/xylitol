// ~keep
// C2e 执行与代码模式原子行：bash stdout/stderr 分流、Aborted/Indeterminate、失败默认展开、>64 KiB CAS 尾读续读与 run_code 三段嵌套。

import { computed, Text, View } from "nsh";
import { summarizeToolCall } from "../../selectors";
import type { AppStore, TranscriptItem } from "../../store";
import {
  boundOutputStreamChunks,
  boundToolOutputWindow,
  TOOL_PREVIEW_MAX_CHARS,
  TOOL_PREVIEW_MAX_LINES,
} from "../../store";
import {
  Button,
  CollapsibleRow,
  Icon,
  type IconName,
  type SemanticTone,
} from "../../ui";
import { StreamBand } from "./StreamBand";
import {
  firstLine,
  formatBytes,
  formatDuration,
  lineCount,
  parseObject,
  shortHash,
  stringField,
  utf8ByteLength,
} from "./helpers";
import { shortcutLabel } from "../shortcutLabel";
import { STREAM_IDS } from "./ids";

const CAS_TAIL_THRESHOLD = 64 * 1024;

function statusIcon(item: TranscriptItem): IconName {
  if (item.status === "aborted") return "aborted";
  if (item.isError) return "error";
  if (item.status === "running") return "running";
  if (item.status === "planned") return "pending";
  return "check";
}

function statusTone(item: TranscriptItem): SemanticTone {
  if (item.status === "aborted") return "warning";
  if (item.isError) return "danger";
  if (item.status === "running") return "primary";
  if (item.status === "planned") return "neutral";
  return "success";
}

export function ExecAndCodeModeRow(props: { store: AppStore; item: () => TranscriptItem }) {
  const wireName = computed(() => props.item().wireName ?? "");
  const isRunCode = computed(() => wireName() === "run_code");
  const isIndeterminate = computed(
    () => props.item().role === "system" && props.item().systemKind === "indeterminate",
  );
  const toolCallId = computed(() => props.item().toolCallId ?? "");
  const rowKey = computed(() => `tool:${toolCallId() || props.item().id}`);
  const summary = computed(() =>
    summarizeToolCall({
      wireName: wireName(),
      argumentsText: props.item().argumentsText,
      outputText: props.item().outputText,
      sideEffect: typeof props.item().sideEffect === "string" ? props.item().sideEffect : undefined,
      durationMs: props.item().durationMs,
      exitCode: props.item().exitCode ?? null,
    }),
  );
  const args = computed(() => parseObject(props.item().argumentsText));
  const command = computed(
    () => stringField(args(), ["command", "cmd"]) || summary().target,
  );
  const codeSource = computed(
    () =>
      summary().codeSource ||
      stringField(args(), ["code", "script"]),
  );
  const outputChunks = computed(() => props.item().outputChunks ?? []);
  const visibleChunks = computed(() =>
    boundOutputStreamChunks(
      outputChunks(),
      TOOL_PREVIEW_MAX_CHARS,
      TOOL_PREVIEW_MAX_LINES,
    ),
  );
  const outputText = computed(
    () => props.item().outputText ?? props.item().text ?? "",
  );
  const loadedTail = computed(() => Boolean(props.item().loadedTail));
  const fullOutput = computed(() => {
    if (loadedTail()) return outputText();
    const chunks = visibleChunks()
      .map((chunk) => chunk.text)
      .join("");
    const full = outputText();
    const combined = full.length >= chunks.length ? full : chunks;
    return boundToolOutputWindow(
      combined,
      TOOL_PREVIEW_MAX_CHARS,
      TOOL_PREVIEW_MAX_LINES,
    );
  });
  const shownOutput = computed(() => {
    if (loadedTail()) return outputText();
    return boundToolOutputWindow(
      outputText(),
      TOOL_PREVIEW_MAX_CHARS,
      TOOL_PREVIEW_MAX_LINES,
    );
  });
  const preview = computed(() => {
    return firstLine(fullOutput());
  });
  const outputLineTotal = computed(() => {
    const raw = fullOutput().replace(/\r\n/g, "\n");
    if (!raw) return 0;
    const trimmed = raw.endsWith("\n") ? raw.slice(0, -1) : raw;
    return trimmed.length === 0 ? 0 : trimmed.split("\n").length;
  });
  const previewMore = computed(() => {
    const total = outputLineTotal();
    return total > 1 ? `还有 ${total - 1} 行 · ${shortcutLabel("ctrl+o")} 展开` : "";
  });
  const nestedCalls = computed(() => props.item().nestedCalls ?? []);
  const defaultOpen = computed(() => {
    const item = props.item();
    if (isRunCode()) return true;
    if (item.isError) return true;
    if (item.status === "running" || item.status === "aborted") return true;
    return false;
  });
  const isOpen = () => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, rowKey())) return Boolean(map[rowKey()]);
    return defaultOpen();
  };
  const mapKeyOpen = (key: string, fallback: boolean): boolean => {
    const map = props.store.expandedItemIds();
    if (Object.prototype.hasOwnProperty.call(map, key)) return Boolean(map[key]);
    return fallback;
  };
  const stateText = computed(() => {
    const item = props.item();
    if (isIndeterminate()) return "状态待恢复";
    if (item.status === "aborted") {
      return `已中止${item.abortReason ? ` · ${item.abortReason}` : ""}`;
    }
    if (item.status === "running") return "运行中";
    if (item.status === "planned") return "排队中";
    const duration = formatDuration(item.durationMs);
    if (item.isError) {
      const code = typeof item.exitCode === "number" ? `exit ${item.exitCode}` : "失败";
      return duration ? `${code} · ${duration}` : code;
    }
    return duration ? `完成 · ${duration}` : "完成";
  });
  const meta = computed(() => {
    const parts: string[] = [];
    if (
      !isRunCode() &&
      summary().meta &&
      !stateText().includes(summary().meta)
    ) {
      parts.push(summary().meta);
    }
    parts.push(stateText());
    return parts.join(" · ");
  });
  const detail = computed(() => {
    if (isRunCode()) {
      const base = summary().meta || "脚本执行";
      const audit = nestedCalls().length > 0 ? ` · ${nestedCalls().length} 次工具调用` : "";
      return `${base}${audit}`;
    }
    return command();
  });
  const casRef = computed(() => props.item().casRef ?? null);
  const casLarge = computed(() => {
    const ref = casRef();
    return Boolean(ref && ref.byte_len > CAS_TAIL_THRESHOLD);
  });
  const casAtEnd = computed(() => {
    const ref = casRef();
    const offset = props.item().offset;
    return Boolean(ref && typeof offset === "number" && offset >= ref.byte_len);
  });
  const casMeta = computed(() => {
    const ref = casRef();
    if (!ref) return "";
    const loaded = formatBytes(utf8ByteLength(props.item().outputText ?? ""));
    return `CAS · 已载 ${loaded} / ${formatBytes(ref.byte_len)} · cas:${shortHash(ref.blake3)}`;
  });

  // ~keep 失败/中止/待恢复与成功完成属于高关注执行行，保留 2px 语义竖条；运行/排队等常规执行行仅低对比色带。
  const attentionTone = computed<SemanticTone | null>(() => {
    if (isIndeterminate()) return "warning";
    if (props.item().status === "aborted") return "warning";
    if (props.item().isError) return "danger";
    if (props.item().status === "completed") return "success";
    return null;
  });

  return (
    <View testID={STREAM_IDS.execRow(props.item().id)}>
      <If when={isIndeterminate()}>
        {() => (
          <StreamBand
            testID={STREAM_IDS.execIndeterminate(props.item().id)}
            striped
            tone="warning"
          >
            <View class="flex-row items-center gap-1.5">
              <Icon name="alert" tone="warning" size="xs" />
              <Text class="select-none text-xs font-semibold text-foreground">
                {props.item().toolCallId ?? "工具"}
              </Text>
              <Text class="select-text text-xs text-warning">
                {`状态待恢复：${props.item().text}`}
              </Text>
            </View>
          </StreamBand>
        )}
      </If>

      <If when={!isIndeterminate()}>
        {() => (
          <StreamBand
            testID={STREAM_IDS.execBand(props.item().id)}
            striped={attentionTone() !== null}
            tone={attentionTone() ?? "neutral"}
          >
            <CollapsibleRow
              testID={STREAM_IDS.execCollapse(props.item().id)}
              triggerTestID={STREAM_IDS.execTrigger(props.item().id)}
              open={isOpen()}
              title={wireName() || "exec"}
              detail={detail()}
              meta={meta()}
              statusIcon={statusIcon(props.item())}
              statusTone={statusTone(props.item())}
              accessibilityLabel={`${wireName() || "exec"} 输出`}
              onToggle={() => props.store.setItemExpanded(rowKey(), !isOpen())}
            >
              <If when={isRunCode()}>
                {() => (
                  <View class="gap-1 pl-2">
                    <CollapsibleRow
                      testID={STREAM_IDS.runCodeScript(props.item().id)}
                      triggerTestID={STREAM_IDS.runCodeScriptTrigger(props.item().id)}
                      open={mapKeyOpen(`${rowKey()}:script`, false)}
                      title="脚本源码"
                      detail={`${lineCount(codeSource())} 行 JS`}
                      onToggle={() =>
                        props.store.setItemExpanded(
                          `${rowKey()}:script`,
                          !mapKeyOpen(`${rowKey()}:script`, false),
                        )
                      }
                    >
                      <Text
                        testID={STREAM_IDS.runCodeSource(props.item().id)}
                        class="select-text text-xs text-muted-foreground"
                      >
                        {codeSource() || "无脚本文本"}
                      </Text>
                    </CollapsibleRow>

                    <CollapsibleRow
                      testID={STREAM_IDS.runCodeAudit(props.item().id)}
                      triggerTestID={STREAM_IDS.runCodeAuditTrigger(props.item().id)}
                      open={mapKeyOpen(`${rowKey()}:audit`, true)}
                      title="嵌套调用审计"
                      detail={`${nestedCalls().length} 次`}
                      onToggle={() =>
                        props.store.setItemExpanded(
                          `${rowKey()}:audit`,
                          !mapKeyOpen(`${rowKey()}:audit`, true),
                        )
                      }
                    >
                      <If when={nestedCalls().length > 0}>
                        {() => (
                          <View class="gap-0.5 pl-2">
                            <Each
                              of={nestedCalls()}
                              key={(entry, index) => `${entry.wire_name}-${index}`}
                            >
                              {(entry) => {
                                const failed = () =>
                                  entry().is_error === true || entry().ok === false;
                                const duration = () => formatDuration(entry().duration_ms);
                                const targetText = () =>
                                  stringField(entry() as Record<string, unknown>, [
                                    "path",
                                    "pattern",
                                    "target",
                                    "summary",
                                  ]);
                                return (
                                  <View class="flex-row items-center gap-1.5">
                                    <Icon
                                      name={failed() ? "error" : "check"}
                                      tone={failed() ? "danger" : "success"}
                                      size="xs"
                                    />
                                    <Text class="select-none text-xs font-semibold text-foreground">
                                      {entry().wire_name}
                                    </Text>
                                    <If when={targetText().length > 0}>
                                      {() => (
                                        <Text class="select-none text-xs text-muted-foreground">
                                          {targetText()}
                                        </Text>
                                      )}
                                    </If>
                                    <If when={duration().length > 0}>
                                      {() => (
                                        <Text class="select-none text-xs text-muted-foreground">
                                          {duration()}
                                        </Text>
                                      )}
                                    </If>
                                  </View>
                                );
                              }}
                            </Each>
                          </View>
                        )}
                      </If>
                      <If when={nestedCalls().length === 0}>
                        {() => (
                          <Text class="select-none text-xs text-muted-foreground">
                            无嵌套调用
                          </Text>
                        )}
                      </If>
                    </CollapsibleRow>

                    <CollapsibleRow
                      testID={STREAM_IDS.runCodeResult(props.item().id)}
                      triggerTestID={STREAM_IDS.runCodeResultTrigger(props.item().id)}
                      open={mapKeyOpen(`${rowKey()}:result`, true)}
                      title="返回值"
                      onToggle={() =>
                        props.store.setItemExpanded(
                          `${rowKey()}:result`,
                          !mapKeyOpen(`${rowKey()}:result`, true),
                        )
                      }
                    >
                      <Text
                        testID={STREAM_IDS.runCodeOutput(props.item().id)}
                        class="select-text text-xs text-muted-foreground"
                      >
                        {boundToolOutputWindow(
                          outputText(),
                          TOOL_PREVIEW_MAX_CHARS,
                          TOOL_PREVIEW_MAX_LINES,
                        ) || "无输出"}
                      </Text>
                    </CollapsibleRow>
                  </View>
                )}
              </If>

              <If when={!isRunCode()}>
                {() => (
                  <View class="gap-1 bg-surface-code px-2 py-1">
                    <If when={outputChunks().length > 0}>
                      {() => (
                        <View class="gap-0.5">
                          <Each
                            of={visibleChunks()}
                            key={(chunk, index) => `${chunk.stream}-${index}`}
                          >
                            {(chunk, index) => {
                              const isStderr = () => chunk().stream === "stderr";
                              return (
                                <View
                                  testID={STREAM_IDS.execChunk(props.item().id, index())}
                                >
                                  <Text
                                    testID={
                                      isStderr()
                                        ? STREAM_IDS.execStderr(props.item().id, index())
                                        : STREAM_IDS.execStdout(props.item().id, index())
                                    }
                                    class={
                                      isStderr()
                                        ? "select-text text-xs text-warning"
                                        : "select-text text-xs text-foreground"
                                    }
                                  >
                                    {chunk().text}
                                  </Text>
                                </View>
                              );
                            }}
                          </Each>
                        </View>
                      )}
                    </If>
                    <If when={outputChunks().length === 0}>
                      {() => (
                        <Text
                          testID={STREAM_IDS.execOutput(props.item().id)}
                          class="select-text text-xs text-muted-foreground"
                        >
                          {shownOutput() || "等待输出…"}
                        </Text>
                      )}
                    </If>
                    <If when={casLarge()}>
                      {() => (
                        <View
                          testID={STREAM_IDS.execCas(props.item().id)}
                          class="flex-row flex-wrap items-center justify-between gap-2 pt-1"
                        >
                          <Text class="select-none text-xs text-muted-foreground">{casMeta()}</Text>
                          <View class="flex-row items-center gap-2">
                            <Button
                              testID={STREAM_IDS.execCasTail(props.item().id)}
                              label="查看末尾"
                              variant="secondary"
                              onPress={() => {
                                if (toolCallId()) void props.store.readCasTail(toolCallId(), 8192);
                              }}
                            />
                            <Button
                              testID={STREAM_IDS.execCasMore(props.item().id)}
                              label="加载更多"
                              variant="secondary"
                              disabled={casAtEnd()}
                              onPress={() => {
                                if (toolCallId()) void props.store.readCasMore(toolCallId(), 32768);
                              }}
                            />
                          </View>
                        </View>
                      )}
                    </If>
                  </View>
                )}
              </If>
            </CollapsibleRow>

            <If when={!isOpen() && preview().length > 0}>
              {() => (
                <View class="gap-0 pl-4">
                  <Text
                    testID={STREAM_IDS.execPreview(props.item().id)}
                    class="select-text text-xs text-muted-foreground"
                  >
                    {preview()}
                  </Text>
                  <If when={previewMore().length > 0}>
                    {() => (
                      <Text
                        testID={STREAM_IDS.execPreviewMore(props.item().id)}
                        class="select-none text-xs text-muted-foreground"
                      >
                        {previewMore()}
                      </Text>
                    )}
                  </If>
                </View>
              )}
            </If>
          </StreamBand>
        )}
      </If>
    </View>
  );
}
