// ~keep
// 输入区锚定浮层原语：所有选择型浮层与补全菜单统一锚定在输入区正上方，与输入区严格等宽、清晰边框，覆盖对话流但不挤压重排且不遮挡输入区/底栏。

import {
  context,
  effect,
  keymap,
  Overlay,
  platform,
  Scroll,
  signal,
  Text,
  View,
  windowSize,
  type JSX,
  type Signal,
  type ViewRef,
} from "nsh";
import { Button } from "./Button";
import { Icon } from "./Icon";
import { safeHandler } from "./safe";
import { chromeBarHeightPt, LAYOUT, TONE_CLASSES, type SemanticTone } from "./tokens";

export interface InputAnchorHandle {
  // ~keep
  /** 当前输入区根节点（含 Composer 顶部 1 行保留槽），供 Overlay 定位。 */
  readonly node: Signal<ViewRef | null>;
  // ~keep
  /** 当前输入区可见宽度（与输入框等宽），用于保持浮层严格等宽。 */
  readonly width: Signal<number>;
}

export function createInputAnchorHandle(): InputAnchorHandle {
  return {
    node: signal<ViewRef | null>(null),
    width: signal(0),
  };
}

export const INPUT_ANCHOR_CONTEXT = context<InputAnchorHandle>(createInputAnchorHandle());

export interface FloatingOverlayProps {
  open: boolean;
  title?: string;
  tone?: SemanticTone;
  surface?: "card" | "code";
  testID?: string;
  class?: string;
  bodyMaxHeight?: number;
  closeOnEscape?: boolean;
  onClose?: () => void;
  children?: JSX.Element;
}

export function FloatingOverlay(props: FloatingOverlayProps) {
  const isTerminal = platform.idiom === "terminal";
  const anchor = INPUT_ANCHOR_CONTEXT();
  const anchorTop = signal(0);

  const maxBodyHeight = () => {
    const viewport = windowSize();
    const desired = props.bodyMaxHeight ?? Math.max(120, Math.round(viewport.height * 0.4));
    const topLimit =
      anchorTop() > 0
        ? anchorTop() - (isTerminal ? LAYOUT.cellHeightPt : 24)
        : desired;
    const minimum = isTerminal ? LAYOUT.cellHeightPt * 3 : 96;
    return Math.max(minimum, Math.min(desired, topLimit));
  };

  const panelWidth = () => {
    const viewport = windowSize();
    const maxWidth = Math.max(0, viewport.width - (isTerminal ? 2 * LAYOUT.cellWidthPt : 24));
    const measured = anchor.width();
    const raw = measured > 0 ? measured : maxWidth;
    return Math.max(isTerminal ? LAYOUT.cellWidthPt * 20 : 240, Math.min(raw, maxWidth));
  };

  const scrollMaxHeight = () => {
    const overhead = props.title ? (isTerminal ? LAYOUT.cellHeightPt : 36) : isTerminal ? 2 : 4;
    return Math.max(isTerminal ? LAYOUT.cellHeightPt : 48, maxBodyHeight() - overhead);
  };

  // ~keep 无输入区锚点时回落到视口底部、固定在 Footer 之上，避免只读或 Inspect 场景浮层静默消失。
  const fallbackBottom = () => chromeBarHeightPt(isTerminal) + (isTerminal ? 0 : 8);
  const fallbackLeft = () =>
    Math.max(0, Math.round((windowSize().width - panelWidth()) / 2));

  // ~keep 测量输入区在根视图中的顶部位置，按可用上方空间收紧浮层高度，避免空间不足时翻转到输入区下方。
  effect(() => {
    if (!props.open) return;
    const node = anchor.node();
    if (!node) return;
    const viewport = windowSize();
    void viewport;
    let cancelled = false;
    void node
      .measure()
      .then((measured) => {
        if (cancelled || !measured) return;
        anchorTop.set(measured.pagePosition.y);
        if (measured.bounds.size.width > 0) anchor.width.set(measured.bounds.size.width);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  });

  const surfaceBg = () => (props.surface === "code" ? "bg-surface-code" : "bg-card");
  const tone = () => TONE_CLASSES[props.tone ?? "primary"];
  const closeOverlay = safeHandler(() => props.onClose?.());

  effect(() => {
    if (!props.open || !(props.closeOnEscape ?? true) || !props.onClose) return;
    return keymap.bind("escape", closeOverlay, { when: "always", overFocused: true });
  });

  return (
    <If when={props.open}>
      {() => {
        const titleRow = () => (
          <View
            class={`flex-row items-center justify-between gap-2 ${
              isTerminal ? "px-1" : "px-3 pt-2"
            }`}
          >
            <Text
              role="header"
              class={`select-none text-sm font-semibold ${tone().text}`}
            >
              {props.title ?? ""}
            </Text>
            <If when={!isTerminal && Boolean(props.onClose)}>
              {() => (
                <Button
                  variant="ghost"
                  size="xs"
                  accessibilityLabel={`关闭${props.title ?? "浮层"}`}
                  onPress={closeOverlay}
                >
                  <Icon name="close" tone="neutral" size="xs" />
                </Button>
              )}
            </If>
          </View>
        );

        const frameClass = isTerminal
          ? `flex-col border border-border ${props.class ?? ""}`
          : `flex-col rounded-(--radius) border border-border ${surfaceBg()} ${
              props.class ?? ""
            }`;
        const innerClass = isTerminal
          ? `flex-1 flex-col gap-1 ${surfaceBg()} px-1`
          : "flex-col gap-2 px-3 py-2";

        const panelFrame = (extraStyle?: Record<string, unknown>) => (
          <View
            testID={props.testID}
            role={props.title ? "dialog" : undefined}
            accessibilityLabel={props.title || undefined}
            class={frameClass}
            style={{ width: panelWidth(), ...(extraStyle ?? {}) }}
          >
            {/* ~keep 内层独立填色，避免 TUI 单节点同时含 border 与 bg 时边框被剥离。 */}
            <View class={innerClass}>
              <If when={Boolean(props.title)}>{() => titleRow()}</If>
              <Scroll class="min-h-0" style={{ maxHeight: scrollMaxHeight() }}>
                <View class={isTerminal ? "gap-1" : "gap-2"}>{props.children}</View>
              </Scroll>
            </View>
          </View>
        );

        const node = anchor.node();
        if (node === null) {
          return (
            <Overlay
              style={{
                position: "fixed",
                left: fallbackLeft(),
                bottom: fallbackBottom(),
                width: panelWidth(),
              }}
            >
              {panelFrame()}
            </Overlay>
          );
        }
        return (
          <Overlay
            anchor={node}
            placement="top"
            align="start"
            offset={0}
            margin={isTerminal ? 0 : 8}
          >
            {panelFrame()}
          </Overlay>
        );
      }}
    </If>
  );
}
