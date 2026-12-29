// ~keep
// 无框单行常驻 Footer（16pt / 1 Cell）：消费 formatFooterMetrics，展示状态、模型、effort、ctx 进度、cache% 与费用；左右栏提示为可点击开关，激活态仅反映实际可见。

import { computed, platform, Text, View, type JSX } from "nsh";
import { canShowDocks } from "../navigation";
import { ACTION_IDS } from "../keymap";
import { formatFooterMetrics } from "../selectors";
import type { AppStore } from "../store";
import { shortcutLabel } from "./shortcutLabel";
import {
  Button,
  chromeBarHeightPt,
  Icon,
  TONE_CLASSES,
  type IconName,
  type SemanticTone,
} from "../ui";

export const FOOTER_IDS = {
  root: "footer",
  statusIcon: "footer-status-icon",
  status: "footer-status",
  model: "footer-model",
  effort: "footer-effort",
  alert: "footer-alert",
  ctx: "footer-ctx",
  cache: "footer-cache",
  cost: "footer-cost",
  pluginSlot: "footer-plugin-slot",
  online: "footer-online",
  dockHints: "footer-dock-hints",
  dockLeftToggle: "footer-dock-left-toggle",
  dockRightToggle: "footer-dock-right-toggle",
} as const;

function statusIcon(status: string, connectionState: string): IconName {
  if (connectionState === "reconnecting") return "running";
  if (connectionState === "disconnected") return "error";
  switch (status) {
    case "running":
      return "running";
    case "waiting_decision":
      return "alert";
    case "needs_recovery":
      return "error";
    case "budget_exhausted":
      return "error";
    case "archived":
      return "pending";
    case "idle":
      return "ready";
    default:
      return "ready";
  }
}

export function Footer(props: {
  store: AppStore;
  pluginSlot?: () => JSX.Element;
}) {
  const metrics = computed(() =>
    formatFooterMetrics({
      threadStatus: props.store.thread().status,
      activeModelId:
        props.store.activeEpoch()?.model_id ??
        props.store.models()?.default_model_id ??
        null,
      activeReasoningEffort: props.store.activeReasoningEffort(),
      models: props.store.models(),
      meter: props.store.meter(),
      pendingDecisionCount: props.store.pendingDecisions().length,
      connectionState: props.store.connectionState(),
    }),
  );
  const isTerminal = platform.idiom === "terminal";
  const narrow = computed(
    () => props.store.nav().context.viewportClass === "narrow",
  );
  const cols = computed(() => props.store.nav().context.viewportCols);
  const compactStandard = computed(() => !narrow() && cols() < 105);
  // ~keep 仅当终端且具备 Dock 显示能力（>=86 列且非 S3_Inspect）时显示可点击开关，避免 80 列误显被截断。
  const showDockHints = computed(
    () =>
      isTerminal &&
      props.store.nav().screen !== "S3_Inspect" &&
      canShowDocks(props.store.nav().context),
  );
  const dockHint = (actionId: string, edgeLabel: string): string => {
    const primary = props.store
      .keybindings()
      .find((row) => row.actionId === actionId)?.binding;
    if (compactStandard()) return edgeLabel;
    return primary ? `${shortcutLabel(primary)} ${edgeLabel}` : edgeLabel;
  };
  // ~keep 激活态仅反映实际可见性：空间不足隐藏时不点亮开关。
  const dockVisible = (edge: "left" | "right"): boolean =>
    props.store.nav().screen !== "S3_Inspect" &&
    props.store.docks()[edge].open &&
    canShowDocks(props.store.nav().context);
  const dockToggle = (edge: "left" | "right", actionId: string) => {
    const edgeLabel = edge === "left" ? "左栏" : "右栏";
    const selected = dockVisible(edge);
    const iconName =
      edge === "left"
        ? selected
          ? "dockLeftOpen"
          : "dockLeft"
        : selected
          ? "dockRightOpen"
          : "dockRight";
    return (
      <Button
        testID={edge === "left" ? FOOTER_IDS.dockLeftToggle : FOOTER_IDS.dockRightToggle}
        variant="ghost"
        size="xs"
        selected={selected}
        // ~keep 终端选中态避开 reversed+dim 刺眼色块，使用低饱和 primary/20 + 高对比前景。
        class={
          selected
            ? isTerminal
              ? "bg-primary/20 font-semibold"
              : "bg-accent font-semibold"
            : undefined
        }
        accessibilityLabel={`切换${edgeLabel}`}
        onPress={() => props.store.toggleDock(edge)}
      >
        <View class="flex-row items-center gap-0.5">
          <Icon name={iconName} tone={selected ? "primary" : "neutral"} size="xs" />
          <Text
            class={`select-none text-xs ${
              selected ? "font-semibold text-foreground" : "text-muted-foreground"
            }`}
            style={{ numberOfLines: 1 }}
          >
            {dockHint(actionId, edgeLabel)}
          </Text>
        </View>
      </Button>
    );
  };
  const toneClass = () => TONE_CLASSES[metrics().statusTone as SemanticTone];
  const alertTone = () =>
    metrics().statusTone === "danger" ? "text-destructive" : "text-warning";
  const cacheText = () => {
    const percent = metrics().cachePercent;
    return percent === null ? "cache --" : `cache ${percent}%`;
  };
  const cacheClass = () =>
    metrics().cachePercent === null
      ? "select-none text-xs text-muted-foreground"
      : "select-none text-xs font-semibold text-warning";
  const contextText = () => {
    const percent = metrics().contextPercent;
    return percent === null
      ? `ctx ${metrics().contextBar}`
      : `ctx ${metrics().contextBar} ${percent}%`;
  };

  return (
    <View
      testID={FOOTER_IDS.root}
      class={`flex-row items-center gap-2 ${
        isTerminal ? "bg-background" : "border-t border-border bg-surface-code"
      }`}
      style={{ height: chromeBarHeightPt(isTerminal), paddingHorizontal: isTerminal ? 8 : 12 }}
    >
      <View class="flex-row items-center gap-1">
        <Icon
          testID={FOOTER_IDS.statusIcon}
          name={statusIcon(props.store.thread().status, props.store.connectionState())}
          tone={metrics().statusTone as SemanticTone}
          size="xs"
        />
        <Text
          testID={FOOTER_IDS.status}
          class={`select-none text-xs font-semibold ${toneClass().text}`}
          style={{ numberOfLines: 1 }}
        >
          {metrics().statusLabel}
        </Text>
      </View>

      <If when={!narrow()}>
        {() => (
          <View testID={FOOTER_IDS.model} class="flex-row items-center gap-1">
            <Icon name="brand" tone="primary" size="xs" />
            <Text
              class="select-none text-xs font-semibold text-foreground"
              style={{ numberOfLines: 1 }}
            >
              {metrics().modelLabel}
            </Text>
          </View>
        )}
      </If>

      <If when={!narrow() && Boolean(metrics().effortLabel)}>
        {() => (
          <View testID={FOOTER_IDS.effort} class="flex-row items-center gap-1">
            <Icon name="skill" tone="skill" size="xs" />
            <Text
              class="select-none text-xs text-skill"
              style={{ numberOfLines: 1 }}
            >
              {`effort: ${metrics().effortLabel}`}
            </Text>
          </View>
        )}
      </If>

      <If when={Boolean(metrics().narrowAlert)}>
        {() => (
          <Text
            testID={FOOTER_IDS.alert}
            class={`select-none text-xs font-semibold ${alertTone()}`}
            style={{ numberOfLines: 1 }}
          >
            {metrics().narrowAlert ?? ""}
          </Text>
        )}
      </If>

      <View class="flex-1" />

      <If when={showDockHints()}>
        {() => (
          <View testID={FOOTER_IDS.dockHints} class="flex-row items-center gap-0.5">
            {dockToggle("left", ACTION_IDS.dockToggleLeft)}
            {dockToggle("right", ACTION_IDS.dockToggleRight)}
          </View>
        )}
      </If>

      <If when={!narrow()}>
        {() => (
          <Text
            testID={FOOTER_IDS.ctx}
            class="select-none text-xs text-muted-foreground"
            style={{ numberOfLines: 1 }}
          >
            {contextText()}
          </Text>
        )}
      </If>

      <Text
        testID={FOOTER_IDS.cache}
        class={cacheClass()}
        style={{ numberOfLines: 1 }}
      >
        {cacheText()}
      </Text>

      <If when={!narrow() && !compactStandard()}>
        {() => (
          <Text
            testID={FOOTER_IDS.cost}
            class="select-none text-xs text-muted-foreground"
            style={{ numberOfLines: 1 }}
          >
            {metrics().costText}
          </Text>
        )}
      </If>

      <If when={!narrow() && Boolean(props.pluginSlot)}>
        {() => (
          <View testID={FOOTER_IDS.pluginSlot} class="flex-row items-center gap-1">
            {props.pluginSlot?.()}
          </View>
        )}
      </If>
    </View>
  );
}
