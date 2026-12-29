// ~keep
// 持久异常引导条：消费 classifyInlineBanner 渲染 5 类持久阻塞态，与右上角瞬态 ToastOverlay 严格分工。

import { Clipboard, Text, View } from "nsh";
import {
  classifyInlineBanner,
  type InlineBannerInput,
  type InlineBannerKind,
} from "../selectors";
import type { AppStore } from "../store";
import {
  Button,
  FacetSurface,
  Icon,
  type IconName,
  safeAsyncHandler,
  safeHandler,
} from "../ui";

export const INLINE_BANNER_IDS = {
  root: "inline-banner-root",
  card: (kind: InlineBannerKind) => `inline-banner-${kind}`,
  icon: (kind: InlineBannerKind) => `inline-banner-icon-${kind}`,
  title: (kind: InlineBannerKind) => `inline-banner-title-${kind}`,
  detail: (kind: InlineBannerKind) => `inline-banner-detail-${kind}`,
  action: (kind: InlineBannerKind) => `inline-banner-action-${kind}`,
  exportGuide: "inline-banner-export-guide",
  exportCopy: "inline-banner-export-copy",
} as const;

export const BANNER_ICON: Readonly<Record<InlineBannerKind, IconName>> = Object.freeze({
  missing_api_key: "alert",
  host_disconnected: "error",
  rate_limited: "running",
  budget_exhausted: "aborted",
  needs_recovery: "rewind",
});

export const BANNER_ACTION_LABEL: Readonly<Record<InlineBannerKind, string>> = Object.freeze({
  missing_api_key: "/model",
  host_disconnected: "立即重连",
  rate_limited: "切换模型",
  budget_exhausted: "在 Inspect 查看",
  needs_recovery: "人工裁决",
});

export function exportGuideFromStore(store: AppStore): string {
  const catalog = store.models();
  const activeId = store.activeEpoch()?.model_id ?? catalog?.default_model_id;
  const active =
    catalog?.models.find((item) => item.model_id === activeId) ??
    catalog?.models[0];
  const provider = active?.provider_name?.trim().toUpperCase();
  const envName =
    provider && provider !== "MOCK"
      ? `${provider.replace(/[^A-Z0-9]/g, "_")}_API_KEY`
      : "ANTHROPIC_API_KEY";
  return `export ${envName}=...`;
}

export function inlineBannerInputFromStore(store: AppStore): InlineBannerInput {
  const rows = store.transcript();
  let rateLimitMessage: string | null = null;
  for (let index = rows.length - 1; index >= 0; index -= 1) {
    const row = rows[index];
    if (row.role === "user" || row.role === "epoch") continue;
    if (row.isError) {
      if (/(?:429|rate.?limit|限流)/i.test(row.text)) {
        rateLimitMessage = row.text;
      }
      break;
    }
    if (row.role === "assistant" && row.text.trim().length > 0) break;
    if (
      row.role === "system" &&
      (row.systemKind === "turn_summary" ||
        row.systemKind === "info" ||
        row.systemKind === "cancel")
    ) {
      break;
    }
  }
  return {
    threadStatus: store.thread().status,
    connectionState: store.connectionState(),
    missingApiKey: store.isMissingApiKey(),
    rateLimitMessage,
  };
}

export interface BannerActionHandlers {
  onOpenModel?: () => void;
  onOpenInspect?: () => void;
  onReconnect?: () => void;
  onReviewRecovery?: () => void;
}

export function runBannerAction(
  current: InlineBannerKind,
  handlers: BannerActionHandlers,
): void {
  if (current === "missing_api_key" || current === "rate_limited") {
    handlers.onOpenModel?.();
    return;
  }
  if (current === "host_disconnected") {
    handlers.onReconnect?.();
    return;
  }
  if (current === "budget_exhausted") {
    handlers.onOpenInspect?.();
    return;
  }
  handlers.onReviewRecovery?.();
}

export interface InlineBannerProps {
  input: InlineBannerInput;
  exportGuide?: string;
  onOpenModel?: () => void;
  onOpenInspect?: () => void;
  onReconnect?: () => void;
  onReviewRecovery?: () => void;
  onExportCopied?: () => void;
}

export function InlineBanner(props: InlineBannerProps) {
  const banner = () => classifyInlineBanner(props.input);
  const guide = () => props.exportGuide ?? "export ANTHROPIC_API_KEY=...";
  const kind = () => banner()?.kind ?? "missing_api_key";
  const tone = () => banner()?.tone ?? "warning";

  const copyExport = safeAsyncHandler(async () => {
    try {
      await Clipboard.writeText(guide());
    } catch {
      // ~keep 终端/测试环境可能无剪贴板后端，复制失败不阻断提示反馈。
    }
    props.onExportCopied?.();
  });
  const runAction = safeHandler(() => {
    runBannerAction(kind(), {
      onOpenModel: props.onOpenModel,
      onOpenInspect: props.onOpenInspect,
      onReconnect: props.onReconnect,
      onReviewRecovery: props.onReviewRecovery,
    });
  });

  return (
    <If when={banner() !== null}>
      {() => (
        <View testID={INLINE_BANNER_IDS.root} class="px-3 pb-4">
          <FacetSurface
            testID={INLINE_BANNER_IDS.card(kind())}
            tone={tone()}
            elevation="focus"
            class="gap-1"
          >
            <View class="flex-row items-center justify-between gap-2">
              <View class="flex-row items-center gap-1.5">
                <Icon
                  testID={INLINE_BANNER_IDS.icon(kind())}
                  name={BANNER_ICON[kind()]}
                  tone={tone()}
                  size="sm"
                />
                <Text
                  testID={INLINE_BANNER_IDS.title(kind())}
                  class="select-none text-xs font-semibold text-foreground"
                >
                  {banner()?.title ?? ""}
                </Text>
              </View>
              <Button
                testID={INLINE_BANNER_IDS.action(kind())}
                label={BANNER_ACTION_LABEL[kind()]}
                variant="ghost"
                size="sm"
                onPress={runAction}
              />
            </View>
            <Text
              testID={INLINE_BANNER_IDS.detail(kind())}
              class="select-text text-xs text-muted-foreground"
            >
              {banner()?.detail ?? ""}
            </Text>
            <If when={kind() === "missing_api_key"}>
              {() => (
                <View class="flex-row items-center justify-between gap-2 rounded-(--radius) bg-surface-code px-2 py-1">
                  <Text
                    testID={INLINE_BANNER_IDS.exportGuide}
                    class="flex-1 select-text text-xs text-foreground"
                  >
                    {guide()}
                  </Text>
                  <Button
                    testID={INLINE_BANNER_IDS.exportCopy}
                    label="复制"
                    variant="ghost"
                    size="sm"
                    onPress={copyExport}
                  />
                </View>
              )}
            </If>
          </FacetSurface>
        </View>
      )}
    </If>
  );
}
