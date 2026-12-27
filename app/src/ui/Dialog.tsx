// ~keep
// 受控模态弹窗壳：基于 nsh 0.11 原生 Dialog 构建（无 Modal），统一 closeOnEscape / closeOnBackdropPress 与无框 FacetSurface 外观。

import { platform, Scroll, Text, View, windowSize, type JSX } from "nsh";
import { Dialog as BaseDialog, type DialogChangeReason } from "nsh/base";
import { FacetSurface } from "./FacetSurface";
import { safeHandler, type HandlerErrorSink } from "./safe";
import type { SemanticTone } from "./tokens";

export interface UiDialogProps {
  open: boolean;
  title: string;
  tone?: SemanticTone;
  role?: "dialog" | "alertdialog";
  closeOnEscape?: boolean;
  closeOnBackdropPress?: boolean;
  testID?: string;
  class?: string;
  onOpenChange?: (e: { open: boolean; reason: DialogChangeReason }) => void;
  onError?: HandlerErrorSink;
  children?: JSX.Element;
}

export function Dialog(props: UiDialogProps) {
  const handleOpenChange = safeHandler(
    (e: { open: boolean; reason: DialogChangeReason }) => {
      props.onOpenChange?.(e);
    },
    props.onError,
  );
  const isTerminal = platform.idiom === "terminal";
  const bodyMaxHeight = () => Math.max(120, windowSize().height - 160);
  const titleRow = (
    <View class="flex-row items-center justify-between">
      <Text class="select-none text-sm font-semibold text-foreground">
        {props.title}
      </Text>
    </View>
  );

  return (
    <BaseDialog
      testID={props.testID}
      open={props.open}
      role={props.role ?? "dialog"}
      accessibilityLabel={props.title}
      closeOnEscape={props.closeOnEscape ?? true}
      closeOnBackdropPress={props.closeOnBackdropPress ?? true}
      backdropClass="bg-background/60"
      class={isTerminal ? "flex-1" : `w-full max-w-xl ${props.class ?? ""}`}
      onOpenChange={handleOpenChange}
    >
      {isTerminal ? (
        <View class="flex-1 items-center justify-center bg-background p-4">
          <FacetSurface
            tone={props.tone ?? "primary"}
            elevation="focus"
            class={`w-full max-w-4xl min-h-0 bg-card ${props.class ?? ""}`}
          >
            {titleRow}
            <Scroll class="flex-1" style={{ maxHeight: bodyMaxHeight() }}>
              {props.children}
            </Scroll>
          </FacetSurface>
        </View>
      ) : (
        <FacetSurface tone={props.tone ?? "primary"} elevation="focus" class="gap-2">
          {titleRow}
          {props.children}
        </FacetSurface>
      )}
    </BaseDialog>
  );
}
