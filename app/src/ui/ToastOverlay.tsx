// ~keep
// 榜样组件：右上角非抢焦点瞬态通知浮层。实证 nsh 0.11.0 TUI ToastStack 会覆盖底栏输入框，故 TUI 固定用非可聚焦 Overlay 并在顶栏展开时下移 1 行避让。

import { Overlay, platform, reduceMotion, Text, View } from "nsh";
import { Button } from "./Button";
import { Toast, ToastStack } from "nsh/base";
import type { ToastItem, ToastVariant } from "../store";
import { Icon } from "./Icon";
import type { IconName, IconTier } from "./icons";
import { POPUP_MOTION } from "./motion";
import { chromeBarHeightPt, LAYOUT, TONE_CLASSES, type SemanticTone } from "./tokens";

export const TOAST_IDS = {
  overlay: "toast-overlay",
  item: (id: string) => `toast-item-${id}`,
  message: "toast-message",
  stack: "toast-stack",
} as const;

const TOAST_TONE: Readonly<Record<ToastVariant, SemanticTone>> = Object.freeze({
  info: "primary",
  success: "success",
  warning: "warning",
  error: "danger",
});

const TOAST_ICON: Readonly<Record<ToastVariant, IconName>> = Object.freeze({
  info: "brand",
  success: "check",
  warning: "alert",
  error: "error",
});

export interface ToastOverlayProps {
  toasts: () => ToastItem[];
  headerVisible?: () => boolean;
  iconTier?: IconTier;
  onDismiss?: (id: string) => void;
}

export function ToastOverlay(props: ToastOverlayProps) {
  const isTerminal = platform.idiom === "terminal";
  const latest = () => {
    const list = props.toasts();
    return list.length > 0 ? list[list.length - 1] : null;
  };
  const topOffset = () => {
    const visible = props.headerVisible ? props.headerVisible() : false;
    return visible ? chromeBarHeightPt(isTerminal) : 0;
  };

  if (isTerminal) {
    return (
      <If when={latest()}>
        {(item) => {
          const toneKey = () => TOAST_TONE[item().variant];
          const tone = () => TONE_CLASSES[toneKey()];
          const iconName = () => TOAST_ICON[item().variant];
          return (
            <Overlay
              testID={TOAST_IDS.overlay}
              style={{
                position: "fixed",
                right: 8,
              }}
            >
              <View class="flex-col">
                {/* ~keep nsh 0.11.0 TUI 的 Overlay 会忽略 top 样式，用顶部留白 1 行保证顶栏展开时通知下移。 */}
                <If when={topOffset() > 0}>
                  {() => (
                    <View style={{ height: topOffset() + LAYOUT.cellHeightPt }} />
                  )}
                </If>
                <View
                  testID={TOAST_IDS.item(item().id)}
                  class="flex-row items-center gap-1 bg-popover px-1"
                >
                  <Icon name="stripe" tone={toneKey()} size="xs" iconTier={props.iconTier} />
                  <Icon name={iconName()} tone={toneKey()} size="xs" iconTier={props.iconTier} />
                  <Text
                    testID={TOAST_IDS.message}
                    class={`select-none text-xs font-semibold ${tone().text}`}
                  >
                    {item().message}
                  </Text>
                </View>
              </View>
            </Overlay>
          );
        }}
      </If>
    );
  }

  return (
    <If when={props.toasts().length > 0}>
      {() => (
        <Overlay
          testID={TOAST_IDS.overlay}
          style={{
            position: "fixed",
            top: topOffset() + 8,
            right: 12,
          }}
        >
          <ToastStack
            testID={TOAST_IDS.stack}
            placement="topRight"
            closeOnEscape={false}
            class="w-72 gap-2"
          >
            <Each of={props.toasts()} key={(item) => item.id}>
              {(item) => {
                const toneKey = () => TOAST_TONE[item().variant];
                const tone = () => TONE_CLASSES[toneKey()];
                const iconName = () => TOAST_ICON[item().variant];
                return (
                  <Toast
                    transitionStatus="present"
                    accessibilityLabel={item().message}
                    startingClass={reduceMotion() ? undefined : POPUP_MOTION.startClass}
                    endingClass={reduceMotion() ? undefined : POPUP_MOTION.endClass}
                    class={POPUP_MOTION.transitionClass}
                  >
                    <View
                      testID={TOAST_IDS.item(item().id)}
                      class={`flex-row items-center gap-2 rounded-(--radius) border-t border-r border-b border-border bg-popover px-3 py-1.5 ${tone().stripeBorder}`}
                    >
                      <Icon name={iconName()} tone={toneKey()} size="xs" iconTier={props.iconTier} />
                      <Text
                        testID={TOAST_IDS.message}
                        class={`min-w-0 flex-1 select-none text-xs font-semibold ${tone().text}`}
                      >
                        {item().message}
                      </Text>
                      <Button
                        variant="ghost"
                        size="xs"
                        accessibilityLabel="关闭通知"
                        onPress={() => props.onDismiss?.(item().id)}
                      >
                        <Icon name="close" tone="neutral" size="xs" iconTier={props.iconTier} />
                      </Button>
                    </View>
                  </Toast>
                );
              }}
            </Each>
          </ToastStack>
        </Overlay>
      )}
    </If>
  );
}
