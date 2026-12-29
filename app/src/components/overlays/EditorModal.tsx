// ~keep
// 全屏编辑弹层：Ctrl+G 经单真源 overlay 打开，Dialog + Editor 显式 flex-1/height 占行，不改 raw mode、不调用 $EDITOR。

import { effect, keymap, platform, Text, View, windowSize, type ViewRef } from "nsh";
import type { AppStore } from "../../store";
import {
  Button,
  Dialog,
  EditorView,
  FacetSurface,
  Input,
  safeHandler,
} from "../../ui";
import { OVERLAY_IDS } from "./ids";

export function EditorModal(props: { store: AppStore }) {
  // ~keep TUI/终端宿主没有 Web 编辑器的 Tab 焦点转移；改用受控多行输入承接草稿，避免 Tab 被编辑器缩进吞入。
  const usePlainEditor = platform.idiom === "terminal";
  let doneRef: ViewRef | null = null;

  // ~keep 编辑器会吞 Tab 做缩进；弹层内让 Tab/Shift+Tab 把焦点交给「完成」，保持键盘可离开编辑器。
  effect(() => {
    if (props.store.nav().overlay !== "editorModal") return;
    const focusDone = safeHandler(() => doneRef?.focus());
    const tab = keymap.bind("tab", focusDone, { when: "always", overFocused: true });
    const shiftTab = keymap.bind("shift+tab", focusDone, {
      when: "always",
      overFocused: true,
    });
    return () => {
      tab();
      shiftTab();
    };
  });

  return (
    <Dialog
      open={props.store.nav().overlay === "editorModal"}
      title="编辑输入"
      tone="primary"
      closeOnEscape={false}
      closeOnBackdropPress={false}
      testID={OVERLAY_IDS.editorModal}
      onOpenChange={(event) => {
        if (!event.open) props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }}
    >
      <FacetSurface tone="primary" elevation="well">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="select-none text-xs text-muted-foreground">
            Ctrl+Shift+[ / ] 折叠/展开代码块
          </Text>
          <Button
            testID={OVERLAY_IDS.editorModalDone}
            ref={(node: ViewRef) => {
              doneRef = node;
            }}
            label="完成"
            variant="primary"
            size="sm"
            onPress={() => props.store.dispatchNav({ type: "CLOSE_OVERLAY" })}
          />
        </View>
      </FacetSurface>

      <If
        when={!usePlainEditor}
        else={
          <View class="flex-1 min-h-0">
            <Input
              testID={OVERLAY_IDS.editorModalEditor}
              value={props.store.composerDraft()}
              multiline
              borderless
              autoFocus
              readonly={props.store.isReadOnly()}
              placeholder="输入提示词…"
              class="flex-1 bg-surface-code p-2 text-sm text-foreground"
              onChange={({ value }) => props.store.setComposerDraft(value)}
            />
          </View>
        }
      >
        {() => (
        <EditorView
          testID={OVERLAY_IDS.editorModalEditor}
          value={props.store.composerDraft()}
          language="markdown"
          placeholder="输入提示词…"
          readonly={props.store.isReadOnly()}
          autoFocus
          height={Math.max(240, Math.round(windowSize().height * 0.62))}
          class="flex-1"
          onChange={(value) => props.store.setComposerDraft(value)}
        />
        )}
      </If>
    </Dialog>
  );
}
