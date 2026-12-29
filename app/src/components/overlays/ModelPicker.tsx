// ~keep
// 模型选择弹层：极简 2+3 布局（模型行内展示思考档位 + 底部 3 项详情），切换前走 store 预检并带乱序防护。

import { batch, Clipboard, computed, effect, keymap, signal, Text, View } from "nsh";
import type { ModelCatalogView } from "../../protocol";
import type { AppStore } from "../../store";
import {
  Button,
  Dialog,
  FacetSurface,
  Icon,
  Input,
  safeHandler,
  type SemanticTone,
} from "../../ui";
import { OVERLAY_IDS } from "./ids";

function formatTokens(value?: number | null): string {
  if (value === null || value === undefined || value <= 0) return "—";
  if (value >= 1000) {
    const k = value / 1000;
    return `${Number.isInteger(k) ? k : k.toFixed(1)}k tok`;
  }
  return `${value} tok`;
}

function modalityText(model: ModelCatalogView): string {
  const parts: string[] = [];
  if (model.modalities.image) parts.push("图");
  if (model.modalities.pdf) parts.push("PDF");
  if (model.modalities.audio) parts.push("音频");
  if (model.modalities.video) parts.push("视频");
  return parts.length > 0 ? parts.join(" · ") : "文本";
}

function exportHintFor(model: ModelCatalogView): string {
  const provider = (model.provider_name ?? model.model_id)
    .toUpperCase()
    .replace(/[^A-Z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return `export ${provider || "MODEL"}_API_KEY=...`;
}

function defaultEffortFor(
  model: ModelCatalogView,
  ...preferred: Array<string | null | undefined>
): string | null {
  if (model.reasoning_levels.length === 0) return null;
  for (const value of preferred) {
    if (value && model.reasoning_levels.includes(value)) return value;
  }
  if (model.reasoning_levels.includes("medium")) return "medium";
  return model.reasoning_levels[0];
}

function effortFor(model: ModelCatalogView, effort: string | null): string {
  if (model.reasoning_levels.length === 0) return "";
  return effort && model.reasoning_levels.includes(effort) ? effort : "";
}

export function ModelPicker(props: { store: AppStore }) {
  const catalog = () => props.store.models();
  const allModels = computed<ModelCatalogView[]>(() => catalog()?.models ?? []);
  const searchQuery = signal("");
  const searchFocused = signal(false);
  const models = computed<ModelCatalogView[]>(() => {
    const needle = searchQuery().trim().toLowerCase();
    const rows = allModels();
    if (!needle) return rows;
    return rows.filter((model) => {
      const text = [
        model.model_id,
        model.display_name ?? "",
        model.provider_name ?? "",
        model.profile_name,
      ]
        .join(" ")
        .toLowerCase();
      return text.includes(needle);
    });
  });
  const defaultModelId = (): string => {
    const active = props.store.activeEpoch()?.model_id;
    if (active && allModels().some((model) => model.model_id === active)) return active;
    return catalog()?.default_model_id ?? allModels()[0]?.model_id ?? "";
  };
  const initialModel =
    allModels().find((model) => model.model_id === defaultModelId()) ??
    allModels()[0] ??
    null;
  const selectedModelId = signal(initialModel?.model_id ?? "");
  const selectedEffort = signal<string | null>(
    initialModel ? defaultEffortFor(initialModel, props.store.activeReasoningEffort()) : null,
  );
  const selectedModel = computed<ModelCatalogView | null>(
    () => allModels().find((model) => model.model_id === selectedModelId()) ?? null,
  );

  const preflight = computed(() => {
    const result = props.store.modelPreflight();
    const model = selectedModel();
    if (!result || !model) return null;
    if (result.modelId !== model.model_id) return null;
    if ((result.reasoningEffort ?? "") !== effortFor(model, selectedEffort())) return null;
    return result;
  });
  const preflightState = () => preflight()?.state ?? null;
  const preflightTone = (): SemanticTone => {
    const state = preflightState();
    if (state === "handoff") return "skill";
    if (state === "queued") return "primary";
    return "warning";
  };

  effect(() => {
    if (!selectedModelId() && models().length > 0) selectedModelId.set(defaultModelId());
  });

  effect(() => {
    const model = selectedModel();
    if (!model) return;
    if (model.reasoning_levels.length === 0) {
      if (selectedEffort() !== null) selectedEffort.set(null);
      return;
    }
    const current = selectedEffort();
    if (!current || !model.reasoning_levels.includes(current)) {
      selectedEffort.set(
        defaultEffortFor(model, props.store.activeReasoningEffort(), current),
      );
    }
  });

  effect(() => {
    const model = selectedModel();
    if (!model || !model.available) return;
    void props.store.previewModelSwitch(model.model_id, effortFor(model, selectedEffort()));
  });

  const selectModel = (model: ModelCatalogView) => {
    if (!model.available) return;
    batch(() => {
      selectedModelId.set(model.model_id);
      selectedEffort.set(
        defaultEffortFor(model, selectedEffort(), props.store.activeReasoningEffort()),
      );
    });
  };

  const selectEffort = (level: string) => {
    selectedEffort.set(level);
  };

  const applySwitch = (mode: "auto" | "in_place" | "handoff") => {
    if (props.store.isReadOnly()) return;
    const model = selectedModel();
    if (!model || !model.available) return;
    const effort = effortFor(model, selectedEffort());
    void props.store
      .switchModel({ model_id: model.model_id, reasoning_effort: effort, mode })
      .then((response) => {
        if (!response) return;
        props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
        const prefix = response.effective_at === "next_turn" ? "已排队切模型 → " : "已切换模型 → ";
        props.store.pushToast(`${prefix}${response.target_model_id}`, "success");
      });
  };

  const moveModelSelection = (delta: number) => {
    const rows = models();
    if (rows.length === 0) return;
    const current = rows.findIndex((model) => model.model_id === selectedModelId());
    const nextIndex =
      current < 0
        ? delta > 0
          ? 0
          : rows.length - 1
        : (current + delta + rows.length) % rows.length;
    const next = rows[nextIndex];
    if (next) selectModel(next);
  };

  const activateSelectedModel = () => {
    const state = preflightState();
    if (state === "in_place") applySwitch("in_place");
    else if (state === "handoff") applySwitch("handoff");
    else if (state === "queued") applySwitch("auto");
  };

  // ~keep 搜索框聚焦期间以 forFocus 接管上下键，TUI 才不会被输入框原生方向键吞掉；Enter 走搜索框 onSubmit。
  effect(() => {
    if (!searchFocused()) return;
    const up = keymap.bind(
      "up",
      safeHandler(() => moveModelSelection(-1)),
      { when: "always", forFocus: true, repeat: true },
    );
    const down = keymap.bind(
      "down",
      safeHandler(() => moveModelSelection(1)),
      { when: "always", forFocus: true, repeat: true },
    );
    return () => {
      up();
      down();
    };
  });

  const forkThread = () => {
    if (props.store.isReadOnly()) return;
    const model = selectedModel();
    if (!model || !model.available) return;
    const effort = effortFor(model, selectedEffort());
    const parent = props.store.thread();
    void props.store
      .newThread({
        parent_thread_id: parent.thread_id,
        fork_at_seq: parent.head_thread_seq,
        title: "分叉对话",
        model_id: model.model_id,
        profile_name: model.profile_name,
      })
      .then((created) => {
        if (!created) return;
        // ~keep 新线程创建即携带目标模型；不再对已分叉线程发起第二次 fork，避免两层嵌套父子链。
        if (effort !== null && effort !== "") {
          void props.store.switchModel({
            thread_id: created.thread.thread_id,
            model_id: model.model_id,
            reasoning_effort: effort,
            mode: "in_place",
          });
        }
        props.store.dispatchNav({ type: "FORK_THREAD" });
        props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
        props.store.pushToast("已 Fork 新对话", "success");
      });
  };

  const copyExport = (hint: string) => {
    void Clipboard.writeText(hint).then(() => {
      props.store.pushToast("已复制 export 提示", "success");
    });
  };

  return (
    <Dialog
      open={props.store.nav().overlay === "modelPicker"}
      title="切换模型 (/model)"
      tone="primary"
      variant="floating"
      closeOnEscape={false}
      testID={OVERLAY_IDS.modelPicker}
      onOpenChange={(event) => {
        if (!event.open) props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }}
    >
      <Text class="select-none text-xs text-muted-foreground">
        点选模型 · 点选思考档位 · 预检后确认
      </Text>

      <Input
        testID={OVERLAY_IDS.modelSearch}
        value={searchQuery()}
        placeholder="搜索模型 / provider…"
        autoFocus
        onChange={({ value }) => searchQuery.set(value)}
        onFocus={() => searchFocused.set(true)}
        onBlur={() => searchFocused.set(false)}
        onSubmit={() => activateSelectedModel()}
      />

      <View testID={OVERLAY_IDS.modelList} class="gap-1">
        <Each of={models()} key={(model) => model.model_id}>
          {(model) => {
            const isSelected = () => selectedModelId() === model().model_id;
            return (
              <View
                testID={OVERLAY_IDS.modelRow(model().model_id)}
                class={`gap-1 rounded-(--radius) px-2 py-1 ${
                  isSelected() ? "bg-accent" : ""
                } ${model().available ? "" : "opacity-55"}`}
              >
                <View class="flex-row items-center justify-between gap-2">
                  <Button
                    testID={OVERLAY_IDS.modelSelect(model().model_id)}
                    variant="ghost"
                    size="sm"
                    selected={isSelected()}
                    disabled={!model().available}
                    accessibilityLabel={`选择模型 ${model().display_name || model().model_id}`}
                    onPress={() => selectModel(model())}
                  >
                    <View class="flex-row items-center gap-1.5">
                      <Icon
                        name={isSelected() ? "ready" : "pending"}
                        tone={isSelected() ? "primary" : "neutral"}
                        size="xs"
                      />
                      <Text
                        class={`select-none text-xs text-foreground ${
                          isSelected() ? "font-semibold" : ""
                        }`}
                      >
                        {model().display_name || model().model_id}
                      </Text>
                    </View>
                  </Button>

                  <If when={isSelected() && model().reasoning_levels.length > 0}>
                    {() => (
                      <View
                        testID={OVERLAY_IDS.modelLevels(model().model_id)}
                        class="flex-row flex-wrap items-center gap-1"
                      >
                        <Each of={model().reasoning_levels} key={(level) => level}>
                          {(level) => (
                            <Button
                              testID={OVERLAY_IDS.modelEffort(model().model_id, level())}
                              variant={selectedEffort() === level() ? "primary" : "ghost"}
                              size="sm"
                              selected={selectedEffort() === level()}
                              label={level()}
                              onPress={() => selectEffort(level())}
                            />
                          )}
                        </Each>
                      </View>
                    )}
                  </If>
                </View>

                <If when={!model().available}>
                  {() => (
                    <View class="flex-row items-center justify-between gap-2">
                      <Text
                        testID={OVERLAY_IDS.modelUnavailable(model().model_id)}
                        class="select-none text-xs text-warning"
                      >
                        {model().unavailable_reason || "当前不可用"}
                      </Text>
                      <View class="flex-row items-center gap-1">
                        <Text
                          testID={OVERLAY_IDS.modelExport(model().model_id)}
                          class="select-text text-xs text-muted-foreground"
                        >
                          {exportHintFor(model())}
                        </Text>
                        <Button
                          testID={OVERLAY_IDS.modelCopy(model().model_id)}
                          variant="ghost"
                          size="sm"
                          label="复制"
                          onPress={() => copyExport(exportHintFor(model()))}
                        />
                      </View>
                    </View>
                  )}
                </If>
              </View>
            );
          }}
        </Each>
      </View>

      <If when={Boolean(selectedModel())}>
        {() => (
          <FacetSurface testID={OVERLAY_IDS.modelDetail} tone="primary" elevation="well">
            <View class="flex-row items-center gap-4">
              <View class="gap-0.5">
                <Text class="select-none text-xs text-muted-foreground">上下文窗口</Text>
                <Text
                  testID={OVERLAY_IDS.modelDetailContext}
                  class="select-none text-xs font-semibold text-foreground"
                >
                  {formatTokens(selectedModel()?.context_window)}
                </Text>
              </View>
              <View class="gap-0.5">
                <Text class="select-none text-xs text-muted-foreground">最大输出</Text>
                <Text
                  testID={OVERLAY_IDS.modelDetailOutput}
                  class="select-none text-xs font-semibold text-foreground"
                >
                  {formatTokens(selectedModel()?.max_output_tokens)}
                </Text>
              </View>
              <View class="gap-0.5">
                <Text class="select-none text-xs text-muted-foreground">支持模态</Text>
                <Text
                  testID={OVERLAY_IDS.modelDetailModalities}
                  class="select-none text-xs font-semibold text-foreground"
                >
                  {selectedModel() ? modalityText(selectedModel() as ModelCatalogView) : "—"}
                </Text>
              </View>
            </View>
          </FacetSurface>
        )}
      </If>

      <If when={Boolean(preflight())}>
        {() => (
          <FacetSurface testID={OVERLAY_IDS.modelPreflight} tone={preflightTone()} elevation="well">
            <If when={preflightState() === "in_place"}>
              {() => (
                <View class="gap-1">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="alert" tone="warning" size="xs" />
                    <Text class="select-none text-xs font-semibold text-warning">同工具契约</Text>
                    <Text class="select-none text-xs text-foreground">
                      {(preflight()?.response.cold_cache_est_tokens ?? 0) > 0
                        ? `— 切换将触发 1 次前缀冷缓存重建（预估 ~${Math.round(
                            (preflight()?.response.cold_cache_est_tokens ?? 0) / 1000,
                          )}k tok）`
                        : "— 切换将触发 1 次前缀冷缓存重建（当前无历史前缀，无需重建缓存）"}
                    </Text>
                  </View>
                  <View class="flex-row items-center gap-2">
                    <Button
                      testID={OVERLAY_IDS.modelForkInplace}
                      variant="secondary"
                      size="sm"
                      disabled={props.store.isReadOnly()}
                      label="Fork 新对话"
                      onPress={forkThread}
                    />
                    <Button
                      testID={OVERLAY_IDS.modelConfirmInplace}
                      variant="primary"
                      size="sm"
                      disabled={props.store.isReadOnly()}
                      label="原地继续"
                      onPress={() => applySwitch("in_place")}
                    />
                  </View>
                </View>
              )}
            </If>

            <If when={preflightState() === "handoff"}>
              {() => (
                <View class="gap-1">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="skill" tone="skill" size="xs" />
                    <Text class="select-none text-xs font-semibold text-skill">工具集变更</Text>
                    <Text class="select-none text-xs text-foreground">
                      — 将自动生成上下文交接摘要并开启干净新上下文段
                    </Text>
                  </View>
                  <View class="flex-row items-center gap-2">
                    <Button
                      testID={OVERLAY_IDS.modelForkHandoff}
                      variant="secondary"
                      size="sm"
                      disabled={props.store.isReadOnly()}
                      label="Fork 新对话"
                      onPress={forkThread}
                    />
                    <Button
                      testID={OVERLAY_IDS.modelConfirmHandoff}
                      variant="primary"
                      size="sm"
                      disabled={props.store.isReadOnly()}
                      label="交接继续"
                      onPress={() => applySwitch("handoff")}
                    />
                  </View>
                </View>
              )}
            </If>

            <If when={preflightState() === "queued"}>
              {() => (
                <View class="gap-1">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="running" tone="primary" size="xs" />
                    <Text class="select-none text-xs font-semibold text-primary">运行中排队</Text>
                    <Text class="select-none text-xs text-foreground">
                      — 模型切换已排队，将在本轮结束后自动生效
                    </Text>
                  </View>
                  <View class="flex-row items-center gap-2">
                    <Button
                      testID={OVERLAY_IDS.modelConfirmQueued}
                      variant="primary"
                      size="sm"
                      disabled={props.store.isReadOnly()}
                      label="确认排队"
                      onPress={() => applySwitch("auto")}
                    />
                  </View>
                </View>
              )}
            </If>
          </FacetSurface>
        )}
      </If>
    </Dialog>
  );
}
