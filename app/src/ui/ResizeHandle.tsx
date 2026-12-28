// ~keep
// 可聚焦分隔条：指针拖拽（PanResponder）与键盘步进、Home/End 到边界；hover/active/focus 高亮，值域由调用方按运行时可用空间给出。
// 垂直用于 Dock 内侧宽度，水平用于栏内上下分屏（TUI 以 ─ 字符分隔，GUI 为 1px 线）。

import { PanResponder, platform, Text, View, type ViewRef } from "nsh";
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
}

export function ResizeHandle(props: UiResizeHandleProps) {
  const isTerminal = platform.idiom === "terminal";
  const horizontal = () => props.orientation === "horizontal";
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
  const responder = PanResponder.create({
    onStartShouldSetPanResponder: () => true,
    onMoveShouldSetPanResponder: () => true,
    onPanResponderGrant: (_event, gestureState) => {
      // ~keep 手势授权即聚焦：点按会被 responder 捕获而不走 onPress，键盘步进必须先拿到焦点。
      nodeRef?.focus();
      basePt = props.valuePt;
      const delta = horizontal() ? (gestureState.dy ?? 0) : (gestureState.dx ?? 0);
      emit(basePt + delta * direction());
    },
    onPanResponderMove: (_event, gestureState) => {
      const delta = horizontal() ? (gestureState.dy ?? 0) : (gestureState.dx ?? 0);
      emit(basePt + delta * direction());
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
        class="items-center justify-center text-muted-foreground hover:text-primary focus-visible:text-primary active:text-primary"
        style={{ height: LAYOUT.cellHeightPt }}
        onPress={() => nodeRef?.focus()}
        onKeyDown={handleKeyDown}
      >
        <Text class="select-none text-xs">{icon("rule")}</Text>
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
        class="self-stretch bg-border hover:bg-primary focus-visible:bg-primary focus-visible:outline-1 focus-visible:outline-ring active:bg-primary"
        style={{ height: 1 }}
        onPress={() => nodeRef?.focus()}
        onKeyDown={handleKeyDown}
      />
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
      class="self-stretch bg-border hover:bg-primary/60 focus-visible:bg-primary active:bg-primary"
      style={{ width: isTerminal ? LAYOUT.cellWidthPt : 6 }}
      // ~keep onPress 让分隔条成为指针命中目标并聚焦自身；拖拽手势按 NSH 语义取消按压，不会误触发。
      onPress={() => nodeRef?.focus()}
      onKeyDown={handleKeyDown}
    />
  );
}
