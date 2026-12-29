// ~keep
// 可聚焦分隔条：指针拖拽（PanResponder）与键盘步进、Home/End 到边界、双击复位；
// TUI 垂直绘制 │ 边界线、水平铺满 ─；Web/GUI 为 7pt 透明命中区 + 居中 1px 细线（hover/focus/drag 高亮主色）。

import { PanResponder, platform, signal, Text, View, windowSize, type ViewRef } from "nsh";
import { icon } from "./icons";
import { safeHandler } from "./safe";
import { LAYOUT } from "./tokens";

export type ResizeHandleOrientation = "vertical" | "horizontal";

export interface UiResizeHandleProps {
  // ~keep
  /** 当前尺寸（pt），拖拽起点与键盘步进的基准。 */
  valuePt: number;
  minPt: number;
  maxPt: number;
  // ~keep 指针向右/向下拖使尺寸增加传 1（左 Dock 内侧 / 上方面板）；反方向传 -1。
  direction?: 1 | -1;
  // ~keep 分隔条方向：vertical（默认，Dock 宽度）或 horizontal（上下分屏）。
  orientation?: ResizeHandleOrientation;
  // ~keep
  /** 键盘单次步进步长（pt），默认垂直 2 Cell、水平 1 Cell。 */
  stepPt?: number;
  accessibilityLabel: string;
  testID?: string;
  onChange: (valuePt: number) => void;
  onReset?: () => void;
}

const TUI_FALLBACK_RULE_COLS = 28;
const TUI_FALLBACK_VERTICAL_ROWS = 24;

export function ResizeHandle(props: UiResizeHandleProps) {
  const isTerminal = platform.idiom === "terminal";
  const horizontal = () => props.orientation === "horizontal";
  const dragging = signal(false);
  const measuredCols = signal(0);
  const measuredRows = signal(0);
  const horizontalRuleText = () => {
    const cols = measuredCols() > 0 ? measuredCols() : TUI_FALLBACK_RULE_COLS;
    return icon("rule").repeat(Math.max(1, cols));
  };
  const verticalRuleText = () => {
    const rows =
      measuredRows() > 0
        ? measuredRows()
        : Math.max(
            1,
            Math.floor(windowSize().height / LAYOUT.cellHeightPt) - 1 || TUI_FALLBACK_VERTICAL_ROWS,
          );
    return Array.from({ length: rows }, () => "│").join("\n");
  };
  const handleTerminalLayout = safeHandler(
    (event: { bounds: { size: { width: number; height: number } } }) => {
      const cols = Math.floor(event.bounds.size.width / LAYOUT.cellWidthPt);
      const rows = Math.floor(event.bounds.size.height / LAYOUT.cellHeightPt);
      if (cols > 0 && cols !== measuredCols()) measuredCols.set(cols);
      if (rows > 0 && rows !== measuredRows()) measuredRows.set(rows);
    },
  );
  const stepPt = () =>
    props.stepPt ?? (horizontal() ? LAYOUT.cellHeightPt : LAYOUT.cellWidthPt * 2);
  const direction = () => props.direction ?? 1;
  const clampPt = (valuePt: number): number =>
    Math.min(props.maxPt, Math.max(props.minPt, Math.round(valuePt)));
  const emit = safeHandler((valuePt: number) => props.onChange(clampPt(valuePt)));

  // ~keep 按下与拖拽都聚焦分隔条：onKeyDown 只落在聚焦视图上，指针操作后要能直接键盘步进（macOS / Web 的 Tab 停留语义）。
  let nodeRef: ViewRef | null = null;
  // ~keep 拖拽基准在手势授权时锁定，移动只按累计位移换算，避免尺寸回写后再次叠加位移。
  let basePt = 0;
  let lastPressAt = 0;
  const handlePress = safeHandler(() => {
    nodeRef?.focus();
    if (!props.onReset) return;
    const now = Date.now();
    if (now - lastPressAt <= 320) {
      lastPressAt = 0;
      props.onReset();
    } else {
      lastPressAt = now;
    }
  });

  const responder = PanResponder.create({
    onStartShouldSetPanResponder: () => true,
    onMoveShouldSetPanResponder: () => true,
    onPanResponderGrant: (_event, gestureState) => {
      // ~keep 手势授权即聚焦：点按会被 responder 捕获而不走 onPress，键盘步进必须先拿到焦点。
      nodeRef?.focus();
      dragging.set(true);
      basePt = props.valuePt;
      const delta = horizontal() ? (gestureState.dy ?? 0) : (gestureState.dx ?? 0);
      emit(basePt + delta * direction());
    },
    onPanResponderMove: (_event, gestureState) => {
      const delta = horizontal() ? (gestureState.dy ?? 0) : (gestureState.dx ?? 0);
      emit(basePt + delta * direction());
    },
    onPanResponderRelease: () => {
      dragging.set(false);
    },
    onPanResponderTerminate: () => {
      dragging.set(false);
    },
    onShouldBlockNativeResponder: () => true,
  });

  const handleKeyDown = safeHandler((event: { key: string }) => {
    switch (event.key) {
      case "ArrowLeft":
        if (horizontal()) return;
        emit(props.valuePt - stepPt() * direction());
        return;
      case "ArrowRight":
        if (horizontal()) return;
        emit(props.valuePt + stepPt() * direction());
        return;
      case "ArrowUp":
        if (!horizontal()) return;
        emit(props.valuePt - stepPt());
        return;
      case "ArrowDown":
        if (!horizontal()) return;
        emit(props.valuePt + stepPt());
        return;
      case "Home":
        emit(props.minPt);
        return;
      case "End":
        emit(props.maxPt);
        return;
      default:
        return;
    }
  });

  if (horizontal() && isTerminal) {
    return (
      <View
        {...responder.panHandlers}
        testID={props.testID}
        ref={(node: ViewRef) => {
          nodeRef = node;
        }}
        focusable
        captureKeys={["arrowup", "arrowdown", "home", "end"]}
        role="adjustable"
        accessibilityLabel={props.accessibilityLabel}
        class="overflow-hidden justify-center"
        style={{ height: LAYOUT.cellHeightPt }}
        onLayout={handleTerminalLayout}
        onPress={handlePress}
        onKeyDown={handleKeyDown}
      >
        <Text
          class={`select-none text-xs ${
            dragging() ? "text-primary" : "text-muted-foreground hover:text-primary"
          }`}
          style={{ numberOfLines: 1 }}
        >
          {horizontalRuleText()}
        </Text>
      </View>
    );
  }

  if (horizontal()) {
    return (
      <View
        {...responder.panHandlers}
        testID={props.testID}
        ref={(node: ViewRef) => {
          nodeRef = node;
        }}
        focusable
        captureKeys={["arrowup", "arrowdown", "home", "end"]}
        role="adjustable"
        accessibilityLabel={props.accessibilityLabel}
        class="group self-stretch justify-center focus-visible:outline-1 focus-visible:outline-ring"
        style={{ height: LAYOUT.resizeHandleHitPt, cursor: "row-resize" }}
        onPress={handlePress}
        onKeyDown={handleKeyDown}
      >
        <View
          class={`self-stretch ${
            dragging()
              ? "bg-primary"
              : "bg-border group-hover:bg-primary group-focus-visible:bg-primary"
          }`}
          style={{ height: 1 }}
        />
      </View>
    );
  }

  if (isTerminal) {
    return (
      <View
        {...responder.panHandlers}
        testID={props.testID}
        ref={(node: ViewRef) => {
          nodeRef = node;
        }}
        focusable
        captureKeys={["arrowleft", "arrowright", "home", "end"]}
        role="adjustable"
        accessibilityLabel={props.accessibilityLabel}
        class="self-stretch overflow-hidden"
        style={{ width: LAYOUT.cellWidthPt }}
        onLayout={handleTerminalLayout}
        onPress={handlePress}
        onKeyDown={handleKeyDown}
      >
        <Text
          class={`select-none text-xs ${
            dragging() ? "text-primary" : "text-muted-foreground hover:text-primary"
          }`}
        >
          {verticalRuleText()}
        </Text>
      </View>
    );
  }

  return (
    <View
      {...responder.panHandlers}
      testID={props.testID}
      ref={(node: ViewRef) => {
        nodeRef = node;
      }}
      focusable
      captureKeys={["arrowleft", "arrowright", "home", "end"]}
      role="adjustable"
      accessibilityLabel={props.accessibilityLabel}
      class="group self-stretch items-center focus-visible:outline-1 focus-visible:outline-ring"
      style={{ width: LAYOUT.resizeHandleHitPt, cursor: "col-resize" }}
      // ~keep onPress 让分隔条成为指针命中目标并聚焦自身；拖拽手势按 NSH 语义取消按压，不会误触发。
      onPress={handlePress}
      onKeyDown={handleKeyDown}
    >
      <View
        class={`flex-1 ${
          dragging()
            ? "bg-primary"
            : "bg-border group-hover:bg-primary group-focus-visible:bg-primary"
        }`}
        style={{ width: 1 }}
      />
    </View>
  );
}
