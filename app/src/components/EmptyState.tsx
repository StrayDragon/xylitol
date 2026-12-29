// ~keep
// 独立非持久起始空态（S1_Start）：复用 Store 草稿/附件/历史与共享提交补全控制器，首条输入同帧退场且不写入历史流。

import { cleanup, computed, effect, keymap, platform, signal, Text, View, type ViewRef } from "nsh";
import { findCommand } from "../commands";
import { ACTION_IDS } from "../keymap";
import type { AppStore } from "../store";
import { MAX_CAS_BLOB_BYTES } from "../transport";
import {
  Button,
  FacetSurface,
  Icon,
  INPUT_ANCHOR_CONTEXT,
  Input,
  safeHandler,
} from "../ui";
import { CompletionMenu } from "./CompletionMenu";
import {
  handleComposerPaste,
  submitComposerDraft,
  useComposerCompletion,
  useComposerHistory,
} from "./composerShared";
import { shortcutLabel } from "./shortcutLabel";

export const EMPTY_STATE_IDS = {
  root: "empty-state",
  project: "empty-project",
  model: "empty-model",
  tools: "empty-tools",
  missingKey: "empty-missing-key",
  input: "empty-input",
  send: "empty-send",
  shortcuts: "empty-shortcuts",
  completion: "empty-completion",
  completionItem: (key: string) => `empty-completion-item-${key}`,
  inputArea: "empty-input-area",
} as const;

export function EmptyState(props: { store: AppStore }) {
  const selectionStart = signal(0);
  const selectionEnd = signal(0);
  const inputAnchor = INPUT_ANCHOR_CONTEXT();
  let anchorNode: ViewRef | null = null;
  cleanup(() => {
    if (anchorNode !== null && inputAnchor.node() === anchorNode) {
      inputAnchor.node.set(null);
    }
  });
  const {
    completionRows,
    completionIndex,
    acceptSelection,
    moveSelection,
    setCompletionIndex,
  } = useComposerCompletion(props.store);
  const { navigateHistory, insertNewline, resetHistory } = useComposerHistory(props.store);
  const inputEditingEnabled = () => {
    const overlay = props.store.nav().overlay;
    return overlay === "none" || overlay === "completion";
  };
  const hasComposerContent = () =>
    props.store.composerDraft().length > 0 ||
    props.store.composerAttachments().length > 0 ||
    props.store.composerPasteChips().length > 0;
  const hasSelection = () => selectionEnd() > selectionStart();

  const modelLabel = () => {
    const catalog = props.store.models();
    const activeId =
      props.store.activeEpoch()?.model_id ?? catalog?.default_model_id;
    if (!catalog) return "尚未读取模型目录";
    const active =
      catalog.models.find((item) => item.model_id === activeId) ??
      catalog.models[0];
    if (!active) return "尚未配置模型";
    return active.display_name || active.model_id;
  };

  const toolOverview = () => {
    const statuses = props.store.mcpStatuses();
    if (statuses.length === 0) return "本地内置工具就绪";
    const ready = statuses.filter((status) => status.phase === "ready");
    const readyTools = ready.reduce(
      (total, status) => total + (status.tool_count ?? 0),
      0,
    );
    return `MCP ${ready.length}/${statuses.length} 就绪 · ${readyTools} 个外部工具`;
  };

  const bindingLabel = (actionId: string, fallback: string) => {
    const row = props.store.keybindings().find((item) => item.actionId === actionId);
    return shortcutLabel(row?.binding ?? fallback);
  };
  const shortcutText = () => {
    const editKey = bindingLabel(ACTION_IDS.composerEditorModal, "ctrl+g");
    const newline =
      platform.idiom === "terminal"
        ? `${bindingLabel(ACTION_IDS.composerNewline, "shift+enter")}/${bindingLabel(
            ACTION_IDS.composerNewlineFallback,
            "ctrl+j",
          )}`
        : bindingLabel(ACTION_IDS.composerNewline, "shift+enter");
    return `Enter 发送 · ${newline} 换行 · ${editKey} 编辑 · / 命令 · @ 文件 · $ 技能`;
  };

  const handleSubmit = (raw: string) => {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return;
    // ~keep 完整命令一次 Enter 直接执行；未命中完整命令才采纳当前补全候选。
    if (
      props.store.nav().overlay === "completion" &&
      !findCommand(trimmed) &&
      completionRows().length > 0
    ) {
      acceptSelection();
      return;
    }
    submitComposerDraft(props.store, raw);
    resetHistory();
  };

  effect(() => {
    const overlay = props.store.nav().overlay;
    if (overlay !== "none" && overlay !== "completion") return;
    const handlers: Record<string, () => void> = {
      [ACTION_IDS.composerNewline]: insertNewline,
      [ACTION_IDS.composerNewlineFallback]: insertNewline,
      [ACTION_IDS.composerHistoryPrev]: () => {
        if (overlay === "completion") moveSelection(-1);
        else navigateHistory(-1);
      },
      [ACTION_IDS.composerHistoryNext]: () => {
        if (overlay === "completion") moveSelection(1);
        else navigateHistory(1);
      },
    };
    const unbinds: Array<() => void> = [];
    for (const row of props.store.keybindings()) {
      const handler = handlers[row.actionId];
      if (!handler) continue;
      const passThrough =
        row.actionId === ACTION_IDS.composerHistoryPrev ||
        row.actionId === ACTION_IDS.composerHistoryNext;
      try {
        unbinds.push(
          keymap.bind(row.binding, safeHandler(handler), {
            when: "always",
            passThrough,
            repeat: passThrough,
          }),
        );
      } catch {
        // ~keep 非法键位已在入库校验时拒绝，此处仅防御原生绑定异常。
      }
    }
    return () => {
      for (const unbind of unbinds) unbind();
    };
  });

  effect(() => {
    if (props.store.nav().overlay !== "completion" || completionRows().length === 0) return;
    return keymap.bind("tab", safeHandler(acceptSelection), { when: "always" });
  });

  const ctrlCActive = computed(
    () =>
      platform.idiom === "terminal" &&
      inputEditingEnabled() &&
      !hasSelection() &&
      (hasComposerContent() || props.store.nav().context.isRunning),
  );
  effect(() => {
    if (!ctrlCActive()) return;
    return keymap.bind(
      "ctrl+c",
      safeHandler(() => {
        if (hasSelection()) return;
        if (hasComposerContent()) {
          props.store.clearComposerDraft();
          selectionStart.set(0);
          selectionEnd.set(0);
          return;
        }
        if (props.store.nav().context.isRunning) props.store.cancel();
      }),
      { when: "always", overFocused: true },
    );
  });

  return (
    <View testID={EMPTY_STATE_IDS.root} class="flex-1 items-center justify-center gap-4 px-4">
      <View class="items-center gap-1">
        <Text class="select-none text-xs text-muted-foreground">项目</Text>
        <Text testID={EMPTY_STATE_IDS.project} class="text-2xl font-semibold text-foreground">
          {props.store.project().name}
        </Text>
        <Text class="select-text text-xs text-muted-foreground">
          {props.store.project().root}
        </Text>
      </View>

      <View class="items-center gap-1">
        <View testID={EMPTY_STATE_IDS.model} class="flex-row items-center gap-1.5">
          <Icon name="brand" tone="primary" size="xs" />
          <Text class="select-none text-sm text-foreground">{modelLabel()}</Text>
        </View>
        <Text testID={EMPTY_STATE_IDS.tools} class="select-none text-xs text-muted-foreground">
          {toolOverview()}
        </Text>
      </View>

      <If when={props.store.isMissingApiKey()}>
        {() => (
          <FacetSurface tone="warning" elevation="well" class="max-w-xl">
            <View testID={EMPTY_STATE_IDS.missingKey} class="flex-row items-center gap-1.5">
              <Icon name="alert" tone="warning" size="xs" />
              <Text class="select-text text-xs text-warning">
                尚未配置可用的模型 API Key，输入 /model 查看配置指引
              </Text>
            </View>
          </FacetSurface>
        )}
      </If>

      <View
        testID={EMPTY_STATE_IDS.inputArea}
        class="mt-3 w-full max-w-xl"
        ref={(node: ViewRef) => {
          anchorNode = node;
          inputAnchor.node.set(node);
        }}
        onLayout={(event) => {
          inputAnchor.width.set(event.bounds.size.width);
        }}
      >
        <If when={props.store.nav().overlay === "completion" && completionRows().length > 0}>
          {() => (
            <CompletionMenu
              testID={EMPTY_STATE_IDS.completion}
              rows={completionRows}
              selectedIndex={completionIndex}
              itemTestID={EMPTY_STATE_IDS.completionItem}
              onSelect={setCompletionIndex}
              onAccept={() => acceptSelection()}
            />
          )}
        </If>
        <FacetSurface tone="primary" elevation="well">
          <View class="flex-row items-start gap-2">
            <Icon name="prompt" tone="primary" size="sm" />
            <Input
              testID={EMPTY_STATE_IDS.input}
              class="flex-1"
              multiline
              borderless
              placeholderClass="placeholder:text-foreground/70"
              placeholder="说说这次要做什么…"
              value={props.store.composerDraft()}
              submitBehavior="submit"
              pasteBehavior="report"
              pasteMaxSize={MAX_CAS_BLOB_BYTES}
              autoFocus
              focusRequest={props.store.composerFocusRequest}
              onChange={({ value }) => {
                resetHistory();
                props.store.setComposerDraft(value);
              }}
              onSubmit={({ text }) => handleSubmit(text)}
              onPaste={(event) => handleComposerPaste(props.store, event)}
              onFocus={() => props.store.setFocusZone("composer")}
              onSelectionChange={({ start, end }) => {
                selectionStart.set(start);
                selectionEnd.set(end);
              }}
            />
            <Button
              testID={EMPTY_STATE_IDS.send}
              label="发送"
              variant="primary"
              size="md"
              onPress={() => handleSubmit(props.store.composerDraft())}
            />
          </View>
        </FacetSurface>
      </View>

      <Text testID={EMPTY_STATE_IDS.shortcuts} class="select-none text-xs text-muted-foreground">
        {shortcutText()}
      </Text>
    </View>
  );
}
