// ~keep
// 受控模态弹窗壳：基于 nsh 0.11 原生 Dialog 构建（无 Modal），统一 closeOnEscape / closeOnBackdropPress 与无框 FacetSurface 外观。

import { Text, View, type JSX } from "nsh";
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

  return (
    <BaseDialog
      testID={props.testID}
      open={props.open}
      role={props.role ?? "dialog"}
      accessibilityLabel={props.title}
      closeOnEscape={props.closeOnEscape ?? true}
      closeOnBackdropPress={props.closeOnBackdropPress ?? true}
      backdropClass="bg-background/60"
      class={`w-full max-w-xl ${props.class ?? ""}`}
      onOpenChange={handleOpenChange}
    >
      <FacetSurface tone={props.tone ?? "primary"} elevation="focus" class="gap-2">
        <View class="flex-row items-center justify-between">
          <Text class="select-none text-sm font-semibold text-foreground">
            {props.title}
          </Text>
        </View>
        {props.children}
      </FacetSurface>
    </BaseDialog>
  );
}
