// ~keep
// 可聚焦分隔条：指针拖拽（PanResponder）与键盘 Left/Right 步进、Home/End 到边界；hover/active/focus 高亮，值域由调用方按运行时可用宽度给出。

import { PanResponder, platform, View, type ViewRef } from "nsh";
import { safeHandler } from "./safe";
import { LAYOUT } from "./tokens";

export interface UiResizeHandleProps {
  // ~keep
  /** 当前宽度（pt），拖拽起点与键盘步进的基准。 */
  valuePt: number;
  minPt: number;
  maxPt: number;
  // ~keep 指针向右拖使宽度增加传 1（左 Dock 内侧），向左拖使宽度增加传 -1（右 Dock 内侧）。
  direction?: 1 | -1;
  // ~keep
  /** 键盘单次步进步长（pt），默认 2 Cell。 */
  stepPt?: number;
  accessibilityLabel: string;
  testID?: string;
  onChange: (valuePt: number) => void;
}

export function ResizeHandle(props: UiResizeHandleProps) {
  const isTerminal = platform.idiom === "terminal";
  const stepPt = () => props.stepPt ?? LAYOUT.cellWidthPt * 2;
  const direction = () => props.direction ?? 1;
  const clampPt = (valuePt: number): number =>
    Math.min(props.maxPt, Math.max(props.minPt, Math.round(valuePt)));
  const emit = safeHandler((valuePt: number) => props.onChange(clampPt(valuePt)));

  // ~keep 按下与拖拽都聚焦分隔条：onKeyDown 只落在聚焦视图上，指针操作后要能直接键盘步进（macOS / Web 的 Tab 停留语义）。
  let nodeRef: ViewRef | null = null;
  // ~keep 拖拽基准在手势授权时锁定，移动只按累计位移换算，避免宽度回写后再次叠加位移。
  let basePt = 0;
  const responder = PanResponder.create({
    onStartShouldSetPanResponder: () => true,
    onMoveShouldSetPanResponder: () => true,
    onPanResponderGrant: (_event, gestureState) => {
      // ~keep 手势授权即聚焦：点按会被 responder 捕获而不走 onPress，键盘步进必须先拿到焦点。
      nodeRef?.focus();
      basePt = props.valuePt;
      emit(basePt + (gestureState.dx ?? 0) * direction());
    },
    onPanResponderMove: (_event, gestureState) => {
      emit(basePt + (gestureState.dx ?? 0) * direction());
    },
    onShouldBlockNativeResponder: () => true,
  });

  const handleKeyDown = safeHandler((event: { key: string }) => {
    switch (event.key) {
      case "ArrowLeft":
        emit(props.valuePt - stepPt() * direction());
        return;
      case "ArrowRight":
        emit(props.valuePt + stepPt() * direction());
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
