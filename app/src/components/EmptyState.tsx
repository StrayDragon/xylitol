// ~keep
// 独立非持久起始空态（S1_Start）：无框 Surface、项目/模型/工具概况与快捷键提示，首条输入同帧退场且不写入历史流。

import { computed, effect, keymap, signal, Text, View } from "nsh";
import { commandArguments, findCommand } from "../commands";
import type { AppStore } from "../store";
import { Button, FacetSurface, Icon, Input, TONE_CLASSES, safeHandler } from "../ui";
import {
  type CompletionRow,
  applyCompletion,
  completionIcon,
  completionKindLabel,
  completionRowsFor,
  tokenFromDraft,
} from "./completion";
import { runCommand } from "./commandRunner";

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
} as const;

export function EmptyState(props: { store: AppStore }) {
  const draft = signal("");
  const completionIndex = signal(0);
  const dismissedToken = signal("");

  const completionRows = computed<CompletionRow[]>(() =>
    completionRowsFor(draft(), props.store.completionFiles(), props.store.completionSkills()),
  );

  const acceptSelection = () => {
    if (props.store.nav().overlay !== "completion") return;
    const rows = completionRows();
    if (rows.length === 0) return;
    const index = Math.min(Math.max(completionIndex(), 0), rows.length - 1);
    const row = rows[index];
    draft.set(applyCompletion(draft(), row.accept));
    props.store.requestComposerFocus();
  };

  const moveCompletion = (delta: number) => {
    const rows = completionRows();
    if (rows.length === 0) return;
    completionIndex.set((completionIndex() + delta + rows.length) % rows.length);
  };

  const modelLabel = () => {
    const catalog = props.store.models();
    if (!catalog) return "尚未读取模型目录";
    const active =
      catalog.models.find((item) => item.model_id === catalog.default_model_id) ??
      catalog.models[0];
    if (!active) return "尚未配置模型";
    return active.display_name || active.model_id;
  };

  const toolOverview = () => {
    const statuses = props.store.mcpStatuses();
    if (statuses.length === 0) {
      return "本地内置工具就绪";
    }
    const ready = statuses.filter((status) => status.phase === "ready");
    const readyTools = ready.reduce(
      (total, status) => total + (status.tool_count ?? 0),
      0,
    );
    return `MCP ${ready.length}/${statuses.length} 就绪 · ${readyTools} 个外部工具`;
  };

  const submitDraft = (raw: string) => {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return;
    const command = findCommand(trimmed);
    if (command) {
      props.store.pushComposerHistory(trimmed);
      draft.set("");
      runCommand(props.store, command, commandArguments(trimmed));
      return;
    }
    props.store.submit(trimmed);
    props.store.dispatchNav({ type: "SUBMIT_PROMPT" });
    draft.set("");
  };

  const handleSubmit = (raw: string) => {
    const trimmed = raw.trim();
    if (trimmed.length === 0) return;
    // ~keep 首页仍保留一次性完整命令直执行；仅在未命中完整命令时走补全采纳，避免 /model 需要两次回车。
    if (
      !findCommand(trimmed) &&
      props.store.nav().overlay === "completion" &&
      completionRows().length > 0
    ) {
      acceptSelection();
      return;
    }
    submitDraft(raw);
  };

  let previousOverlay = "none";
  effect(() => {
    const token = tokenFromDraft(draft());
    const overlay = props.store.nav().overlay;
    if (previousOverlay === "completion" && overlay === "none" && token) {
      dismissedToken.set(token);
    }
    previousOverlay = overlay;
    if (!token) {
      if (dismissedToken() !== "") dismissedToken.set("");
      if (overlay === "completion") {
        props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }
      return;
    }
    if (token.startsWith("@")) {
      void props.store.listProjectFiles(token.slice(1));
    } else if (token.startsWith("$")) {
      void props.store.listSkills();
    }
    if (overlay === "none" && dismissedToken() !== token) {
      props.store.dispatchNav({ type: "OPEN_OVERLAY", kind: "completion" });
    }
  });

  let lastCompletionToken = "";
  effect(() => {
    const token = tokenFromDraft(draft());
    if (token !== lastCompletionToken) {
      lastCompletionToken = token;
      completionIndex.set(0);
    }
  });

  effect(() => {
    const rows = completionRows();
    const index = completionIndex();
    if (rows.length === 0) {
      if (index !== 0) completionIndex.set(0);
    } else if (index >= rows.length) {
      completionIndex.set(0);
    }
  });

  effect(() => {
    if (props.store.nav().overlay !== "completion") return;
    const unbinds = [
      keymap.bind("tab", safeHandler(acceptSelection), { when: "always" }),
      keymap.bind("up", safeHandler(() => moveCompletion(-1)), {
        when: "always",
        passThrough: true,
        repeat: true,
      }),
      keymap.bind("down", safeHandler(() => moveCompletion(1)), {
        when: "always",
        passThrough: true,
        repeat: true,
      }),
    ];
    return () => {
      for (const unbind of unbinds) unbind();
    };
  });

  return (
    <View testID={EMPTY_STATE_IDS.root} class="flex-1 items-center justify-center gap-3 px-4">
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

      <View class="mt-3 w-full max-w-xl">
        <If when={props.store.nav().overlay === "completion" && completionRows().length > 0}>
          {() => (
            <View
              testID={EMPTY_STATE_IDS.completion}
              class="gap-0.5 rounded-(--radius) bg-popover p-1"
            >
              <View class="flex-row items-center justify-between px-1">
                <Text class="select-none text-xs text-muted-foreground">
                  补全候选 · /命令 · @文件 · $技能
                </Text>
                <Text class="select-none text-xs text-muted-foreground">
                  ↑↓ 选择 · Tab/Enter 采纳 · Esc 关闭
                </Text>
              </View>
              <Each of={completionRows()} key={(row) => row.key}>
                {(row, index) => (
                  <Button
                    testID={EMPTY_STATE_IDS.completionItem(row().key)}
                    variant="ghost"
                    selected={completionIndex() === index()}
                    class={`w-full flex-row items-center justify-between rounded-(--radius) px-2 py-1 selected:bg-accent selected:font-semibold ${
                      completionIndex() === index() ? "bg-accent font-semibold" : ""
                    }`}
                    accessibilityLabel={`${row().label} ${row().description}`}
                    onPress={() => {
                      completionIndex.set(index());
                      acceptSelection();
                    }}
                  >
                    <View class="flex-row items-center gap-1.5">
                      <Icon
                        name={completionIcon(row().tone)}
                        tone={row().tone}
                        size="xs"
                      />
                      <Text
                        class={`select-none text-xs font-semibold ${TONE_CLASSES[row().tone].text}`}
                      >
                        {row().label}
                      </Text>
                      <Text
                        class="select-none text-xs text-muted-foreground"
                        style={{ numberOfLines: 1 }}
                      >
                        {row().description}
                      </Text>
                    </View>
                    <Text class="select-none text-xs text-muted-foreground">
                      {completionKindLabel(row().tone)}
                    </Text>
                  </Button>
                )}
              </Each>
            </View>
          )}
        </If>
        <FacetSurface tone="primary" elevation="well">
          <View class="flex-row items-center gap-2">
            <Input
              testID={EMPTY_STATE_IDS.input}
              class="flex-1"
              borderless
              placeholderClass="placeholder:text-foreground/70"
              placeholder="说说这次要做什么…"
              value={draft()}
              submitBehavior="submit"
              autoFocus
              focusRequest={props.store.composerFocusRequest}
              onChange={({ value }) => draft.set(value)}
              onSubmit={({ text }) => handleSubmit(text)}
            />
            <Button
              testID={EMPTY_STATE_IDS.send}
              label="发送"
              variant="primary"
              size="md"
              onPress={() => submitDraft(draft())}
            />
          </View>
        </FacetSurface>
      </View>

      <Text testID={EMPTY_STATE_IDS.shortcuts} class="select-none text-xs text-muted-foreground">
        Enter 发送 · Shift+Enter / Ctrl+J 换行 · / 命令 · @ 文件 · $ 技能
      </Text>
    </View>
  );
}
