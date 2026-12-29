// ~keep
// 命令面板：全量 V1.0 命令、Dock 挂件切换与快捷键自定义；消费 keymap.ts 校验并拒绝终端保留键。

import { computed, signal, Text, View } from "nsh";
import { COMMANDS } from "../../commands";
import {
  ACTION_IDS,
  ACTION_REGISTRY,
  getAction,
  type KeymapBinding,
} from "../../keymap";
import { filterCompletions } from "../../selectors";
import type { AppStore } from "../../store";
import {
  Button,
  Dialog,
  Icon,
  Input,
  SelectableList,
  TONE_CLASSES,
} from "../../ui";
import { runCommand } from "../commandRunner";
import { DOCK_WIDGETS, dockWidgetMeta, primaryEdgeForWidget } from "../dockWidgets";
import { shortcutLabel } from "../shortcutLabel";
import { OVERLAY_IDS } from "./ids";

const SHORTCUT_ACTIONS: readonly string[] = Object.freeze([
  ACTION_IDS.commandPalette,
  ACTION_IDS.composerFollowUp,
  ACTION_IDS.composerNewline,
  ACTION_IDS.composerNewlineFallback,
  ACTION_IDS.composerEditorModal,
  ACTION_IDS.composerCancel,
  ACTION_IDS.composerHistoryPrev,
  ACTION_IDS.composerHistoryNext,
  ACTION_IDS.followUpPromote,
  ACTION_IDS.toggleToolFold,
  ACTION_IDS.focusCards,
  ACTION_IDS.inspectTraceAndDiff,
  ACTION_IDS.inspectPayloadViewer,
  ACTION_IDS.inspectCompare,
  ACTION_IDS.dockToggleLeft,
  ACTION_IDS.dockToggleRight,
  ACTION_IDS.dockViewMenu,
  ACTION_IDS.dockNextView,
  ACTION_IDS.dockSplit,
  ACTION_IDS.dockMerge,
  ACTION_IDS.dockMove,
]);

// ~keep 这些命令自身会切换 screen/overlay，面板不预先关闭以免触发中间态抢焦。
const OVERLAY_TRANSITION_COMMANDS: ReadonlySet<string> = new Set([
  "threads",
  "model",
  "mcp",
  "inspect",
  "help",
]);

function bindingsFor(rows: readonly KeymapBinding[], actionId: string): string[] {
  return rows
    .filter((row) => row.actionId === actionId)
    .map((row) => shortcutLabel(row.binding));
}

export function CommandPalette(props: { store: AppStore }) {
  const query = signal("");
  const shortcutDraft = signal("");
  const selectedAction = signal<string>(ACTION_IDS.commandPalette);
  const shortcutOpen = signal(false);

  const matches = computed(() => filterCompletions("command", query(), COMMANDS));
  const selectedIndex = signal(0);
  const searchFocused = signal(false);
  const safeIndex = () => {
    const rows = matches();
    if (rows.length === 0) return 0;
    return Math.min(Math.max(selectedIndex(), 0), rows.length - 1);
  };
  const actionTitle = () => getAction(selectedAction())?.title ?? selectedAction();
  const selectedBindings = () => bindingsFor(props.store.keybindings(), selectedAction());

  const runSelectedCommand = (commandId: string) => {
    const command = COMMANDS.find((item) => item.id === commandId);
    if (!command) return;
    if (!OVERLAY_TRANSITION_COMMANDS.has(command.id)) {
      props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
    }
    runCommand(props.store, command, []);
  };

  const submitSearch = (): void => {
    const target = matches()[safeIndex()];
    if (target) runSelectedCommand(target.id);
  };

  const saveShortcut = (): void => {
    const result = props.store.setKeybinding(selectedAction(), shortcutDraft());
    if (!result.valid) {
      props.store.pushToast(result.reason ?? "键位非法", "error");
      return;
    }
    props.store.pushToast(`已更新：${shortcutLabel(result.normalized)}`, "success");
    shortcutDraft.set("");
  };

  const chooseDockWidget = (widgetId: string): void => {
    const meta = dockWidgetMeta(widgetId);
    if (!meta) return;
    props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
    // ~keep 命令面板与拖拽/按钮共用 OPEN_VIEW 指令：归属他栏则移动，本栏则切换，空归属则补入并打开目标栏。
    props.store.openDockView(meta.id, primaryEdgeForWidget(meta.id));
  };

  return (
    <Dialog
      open={props.store.nav().overlay === "commandPalette"}
      title="命令面板"
      tone="primary"
      variant="floating"
      closeOnEscape={false}
      testID={OVERLAY_IDS.commandPalette}
      onOpenChange={(event) => {
        if (!event.open) props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }}
    >
      <Input
        testID={OVERLAY_IDS.paletteSearch}
        value={query()}
        placeholder="搜索命令…"
        autoFocus
        onChange={({ value }) => {
          query.set(value);
          selectedIndex.set(0);
        }}
        onFocus={() => searchFocused.set(true)}
        onBlur={() => searchFocused.set(false)}
        onSubmit={() => submitSearch()}
      />

      <View testID={OVERLAY_IDS.paletteCommands} class="gap-0.5">
        <Text class="select-none text-xs text-muted-foreground">
          {`命令（共 ${matches().length} 个）`}
        </Text>
        <SelectableList
          items={() => matches()}
          keyOf={(command) => command.id}
          selectedIndex={() => safeIndex()}
          onSelectedIndexChange={(index) => selectedIndex.set(index)}
          keyboardActive={() => searchFocused()}
          onActivate={(command) => runSelectedCommand(command.id)}
          itemTestID={(command) => OVERLAY_IDS.paletteCommand(command.id)}
          itemAccessibilityLabel={(command) => `执行 ${command.name}`}
          empty={
            <Text class="select-none text-xs text-muted-foreground">暂无匹配命令</Text>
          }
          renderItem={(command, { selected }) => (
            <View class="w-full flex-row items-center justify-between gap-2">
              <View class="flex-row items-center gap-1.5">
                <Text class={`select-none text-xs font-semibold ${TONE_CLASSES.primary.text}`}>
                  {command.name}
                </Text>
                <Text
                  class={`select-none text-xs ${
                    selected ? "text-foreground" : "text-muted-foreground"
                  }`}
                >
                  {command.description}
                </Text>
              </View>
              <Text
                class={`select-none text-xs ${
                  selected ? "text-foreground" : "text-muted-foreground"
                }`}
              >
                {command.category}
              </Text>
            </View>
          )}
        />
      </View>

      <View testID={OVERLAY_IDS.paletteDockWidgets} class="gap-0.5">
        <Text class="select-none text-xs text-muted-foreground">Dock 挂件</Text>
        <View class="flex-row flex-wrap items-center gap-1">
          <Each of={DOCK_WIDGETS} key={(widget) => widget.id}>
            {(widget) => (
              <Button
                testID={OVERLAY_IDS.paletteDock(widget().id)}
                variant="ghost"
                size="sm"
                accessibilityLabel={`切换 Dock 挂件 ${widget().title}`}
                onPress={() => chooseDockWidget(widget().id)}
              >
                <View class="flex-row items-center gap-1">
                  <Icon name="surface" tone="skill" size="xs" />
                  <Text class="select-none text-xs text-foreground">{widget().title}</Text>
                </View>
              </Button>
            )}
          </Each>
        </View>
      </View>

      <View testID={OVERLAY_IDS.paletteShortcuts} class="gap-0.5">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="select-none text-xs text-muted-foreground">
            {`快捷键自定义 · 当前动作：${actionTitle()}`}
          </Text>
          <Button
            testID={OVERLAY_IDS.paletteShortcutsToggle}
            variant="ghost"
            size="sm"
            selected={shortcutOpen()}
            label={shortcutOpen() ? "收起" : "展开"}
            onPress={() => shortcutOpen.update((open) => !open)}
          />
        </View>
        <If when={shortcutOpen()}>
          {() => (
            <View class="gap-0.5">
              <View class="flex-row flex-wrap items-center gap-1">
                <Each of={SHORTCUT_ACTIONS} key={(actionId) => actionId}>
                  {(actionId) => (
                    <Button
                      testID={OVERLAY_IDS.paletteAction(actionId())}
                      variant="ghost"
                      size="sm"
                      selected={selectedAction() === actionId()}
                      label={getAction(actionId())?.title ?? actionId()}
                      onPress={() => selectedAction.set(actionId())}
                    />
                  )}
                </Each>
              </View>
              <Text testID={OVERLAY_IDS.paletteCurrentBinding} class="select-text text-xs text-muted-foreground">
                {selectedBindings().length > 0
                  ? selectedBindings().join(" / ")
                  : "当前未绑定"}
              </Text>
              <View class="flex-row items-center gap-1">
                <Input
                  testID={OVERLAY_IDS.paletteShortcutInput}
                  class="flex-1"
                  value={shortcutDraft()}
                  placeholder="输入新键位，如 mod+shift+p"
                  onChange={({ value }) => shortcutDraft.set(value)}
                  onSubmit={() => saveShortcut()}
                />
                <Button
                  testID={OVERLAY_IDS.paletteShortcutSave}
                  label="保存快捷键"
                  variant="primary"
                  size="sm"
                  onPress={() => saveShortcut()}
                />
              </View>
              <Text class="select-none text-xs text-muted-foreground">
                {`共 ${ACTION_REGISTRY.length} 个动作；终端保留键 Ctrl+M 会被机械拒绝`}
              </Text>
            </View>
          )}
        </If>
      </View>
    </Dialog>
  );
}
