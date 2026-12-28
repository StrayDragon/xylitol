// ~keep
// 全屏编辑弹层：Ctrl+G 经单真源 overlay 打开，Dialog + Editor 显式 flex-1/height 占行，不改 raw mode、不调用 $EDITOR。

import { platform, Text, View, windowSize } from "nsh";
import type { AppStore } from "../../store";
import { Button, Dialog, EditorView, FacetSurface, Input } from "../../ui";
import { OVERLAY_IDS } from "./ids";

export function EditorModal(props: { store: AppStore }) {
  // ~keep TUI/终端宿主没有 Web 编辑器的 Tab 焦点转移；改用受控多行输入承接草稿，避免 Tab 被编辑器缩进吞入。
  const usePlainEditor = platform.os !== "web";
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
          height={Math.max(96, Math.min(240, windowSize().height - 160))}
          class="flex-1"
          onChange={(value) => props.store.setComposerDraft(value)}
        />
        )}
      </If>
    </Dialog>
  );
}
