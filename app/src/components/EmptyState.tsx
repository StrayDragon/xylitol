// ~keep
// 独立非持久起始空态（S1_Start）：无框 Surface、项目/模型/工具概况与快捷键提示，首条输入同帧退场且不写入历史流。

import { signal, Text, View } from "nsh";
import { commandArguments, findCommand } from "../commands";
import type { AppStore } from "../store";
import { Button, FacetSurface, Icon, Input } from "../ui";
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
} as const;

export function EmptyState(props: { store: AppStore }) {
  const draft = signal("");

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
              onSubmit={({ text }) => submitDraft(text)}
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
