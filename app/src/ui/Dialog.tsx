// ~keep
// 受控弹窗壳：基于 nsh 0.11 原生 Dialog 构建（无 Modal），统一 closeOnEscape / closeOnBackdropPress、Web 滚动容器与关闭按钮。

import { platform, reduceMotion, Scroll, Text, View, windowSize, type JSX } from "nsh";
import { Dialog as BaseDialog, type DialogChangeReason } from "nsh/base";
import { Button } from "./Button";
import { FacetSurface } from "./FacetSurface";
import { FloatingOverlay } from "./FloatingOverlay";
import { Icon } from "./Icon";
import { safeHandler, type HandlerErrorSink } from "./safe";
import type { SemanticTone } from "./tokens";

export interface UiDialogProps {
  open: boolean;
  title: string;
  tone?: SemanticTone;
  role?: "dialog" | "alertdialog";
  // ~keep
  /** `modal` 近全屏居中（编辑弹窗等沉浸场景）；`floating` 锚定浮动面板，底层对话保持可辨识。 */
  variant?: "modal" | "floating";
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
  const floating = () => (props.variant ?? "modal") === "floating";
  const bodyMaxHeight = () =>
    floating()
      ? Math.max(120, Math.round(windowSize().height * 0.58))
      : Math.max(200, Math.round(windowSize().height * 0.78));
  const titleRow = (
    <View class="flex-row items-center justify-between gap-2">
      <Text
        role="header"
        class="select-none text-sm font-semibold text-foreground"
      >
        {props.title}
      </Text>
      <If when={!isTerminal && Boolean(props.onOpenChange)}>
        {() => (
          <Button
            variant="ghost"
            size="xs"
            accessibilityLabel={`关闭${props.title}`}
            onPress={() => handleOpenChange({ open: false, reason: "cancel" })}
          >
            <Icon name="close" tone="neutral" size="xs" />
          </Button>
        )}
      </If>
    </View>
  );

  if (floating()) {
    return (
      <FloatingOverlay
        open={props.open}
        title={props.title}
        tone={props.tone}
        testID={props.testID}
        class={props.class}
        bodyMaxHeight={bodyMaxHeight()}
        closeOnEscape={props.closeOnEscape ?? true}
        onClose={
          props.onOpenChange
            ? () => handleOpenChange({ open: false, reason: "cancel" })
            : undefined
        }
      >
        {props.children}
      </FloatingOverlay>
    );
  }

  return (
    <BaseDialog
      testID={props.testID}
      open={props.open}
      role={props.role ?? "dialog"}
      accessibilityLabel={props.title}
      closeOnEscape={props.closeOnEscape ?? true}
      animation={reduceMotion() ? "none" : "fade"}
      closeOnBackdropPress={props.closeOnBackdropPress ?? false}
      backdropClass={isTerminal ? undefined : "bg-background/60"}
      class={
        isTerminal
          ? "flex-1"
          : `w-full max-w-4xl ${props.class ?? ""}`
      }
      style={isTerminal ? undefined : { maxHeight: bodyMaxHeight() + 56 }}
      onOpenChange={handleOpenChange}
    >
      {isTerminal ? (
        <View
          class="flex-1 items-center justify-center bg-background p-4"
        >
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
        <FacetSurface
          tone={props.tone ?? "primary"}
          elevation="focus"
          class="min-h-0 gap-2 border-t border-r border-b border-border"
        >
          {titleRow}
          <Scroll class="flex-1 min-h-0" style={{ maxHeight: bodyMaxHeight() }}>
            <View class="gap-2">{props.children}</View>
          </Scroll>
        </FacetSurface>
      )}
    </BaseDialog>
  );
}
