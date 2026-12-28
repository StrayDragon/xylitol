// ~keep
// 帮助速查弹层：/help 消费动态 keybindings 与 commands 生成当前有效键位与命令表。

import { computed, signal, Text, View } from "nsh";
import { COMMANDS } from "../../commands";
import { ACTION_REGISTRY } from "../../keymap";
import type { AppStore } from "../../store";
import { Dialog, Tabs, type UiTabItem } from "../../ui";
import { shortcutLabel } from "../shortcutLabel";
import { OVERLAY_IDS } from "./ids";

const HELP_TABS: readonly UiTabItem[] = Object.freeze([
  { id: "commands", label: "命令", testID: OVERLAY_IDS.helpTabCommands },
  { id: "shortcuts", label: "快捷键", testID: OVERLAY_IDS.helpTabShortcuts },
]);

export function HelpSheet(props: { store: AppStore }) {
  const activeTab = signal("commands");

  const shortcutActions = computed(() =>
    ACTION_REGISTRY.filter((action) =>
      props.store.keybindings().some((row) => row.actionId === action.id),
    ),
  );

  const bindingsFor = (actionId: string): string[] =>
    props.store
      .keybindings()
      .filter((row) => row.actionId === actionId)
      .map((row) => shortcutLabel(row.binding));

  return (
    <Dialog
      open={props.store.nav().overlay === "helpSheet"}
      title="帮助与快捷键"
      tone="primary"
      variant="floating"
      closeOnEscape={false}
      closeOnBackdropPress={false}
      testID={OVERLAY_IDS.helpSheet}
      onOpenChange={(event) => {
        if (!event.open) props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }}
    >
      <Tabs
        testID={OVERLAY_IDS.helpTabs}
        items={HELP_TABS}
        selectedId={activeTab()}
        accessibilityLabel="帮助分类"
        onSelect={(id) => activeTab.set(id)}
      />

      <If when={activeTab() === "commands"}>
        {() => (
          <View testID={OVERLAY_IDS.helpCommands} class="gap-0.5">
            <Each of={COMMANDS} key={(command) => command.id}>
              {(command) => (
                <View
                  testID={OVERLAY_IDS.helpCommand(command().id)}
                  class="gap-0.5 rounded-(--radius) px-2 py-1 hover:bg-accent"
                >
                  <View class="flex-row items-center justify-between gap-2">
                    <Text
                      class="select-none text-xs font-semibold text-primary"
                      style={{ numberOfLines: 1 }}
                    >
                      {command().name}
                    </Text>
                    <If when={Boolean(command().usage)}>
                      {() => (
                        <Text
                          class="select-text text-xs text-muted-foreground"
                          style={{ numberOfLines: 1 }}
                        >
                          {command().usage ?? ""}
                        </Text>
                      )}
                    </If>
                  </View>
                  <Text
                    class="select-none text-xs text-muted-foreground"
                    style={{ numberOfLines: 2 }}
                  >
                    {command().description}
                  </Text>
                </View>
              )}
            </Each>
          </View>
        )}
      </If>

      <If when={activeTab() === "shortcuts"}>
        {() => (
          <View testID={OVERLAY_IDS.helpShortcuts} class="gap-0.5">
            <Each of={shortcutActions()} key={(action) => action.id}>
              {(action) => (
                <View
                  testID={OVERLAY_IDS.helpShortcut(action().id)}
                  class="flex-row items-center justify-between gap-2 rounded-(--radius) px-2 py-1 hover:bg-accent"
                >
                  <Text
                    class="select-none text-xs text-foreground"
                    style={{ numberOfLines: 1 }}
                  >
                    {action().title}
                  </Text>
                  <Text
                    class="select-text text-xs font-semibold text-primary"
                    style={{ numberOfLines: 1 }}
                  >
                    {bindingsFor(action().id).join(" / ")}
                  </Text>
                </View>
              )}
            </Each>
          </View>
        )}
      </If>
    </Dialog>
  );
}
