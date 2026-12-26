// ~keep
// 全屏编辑弹层：Alt+E 经单真源 overlay 打开，Dialog + Editor 显式 flex-1/height 占行，不改 raw mode、不调用 $EDITOR。

import { Text, View } from "nsh";
import type { AppStore } from "../../store";
import { Button, Dialog, EditorView, FacetSurface } from "../../ui";
import { OVERLAY_IDS } from "./ids";

export function EditorModal(props: { store: AppStore }) {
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

      <EditorView
        testID={OVERLAY_IDS.editorModalEditor}
        value={props.store.composerDraft()}
        language="markdown"
        placeholder="输入提示词…"
        readonly={props.store.isReadOnly()}
        autoFocus
        height={240}
        class="flex-1"
        onChange={(value) => props.store.setComposerDraft(value)}
      />
    </Dialog>
  );
}
