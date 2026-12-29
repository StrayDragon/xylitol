// ~keep
// 动效 Token 真源（对齐 app/DESIGN.md §3.1 Motion Inventory）：全部依赖 NSH 原生 UI 线程过渡并显式带 motion-reduce 降级。

import { reduceMotion } from "nsh";

export const MOTION_DURATION_MS = Object.freeze({
  instant: 120,
  fast: 180,
  base: 240,
  slow: 360,
  surfaceEnter: 200,
  surfaceExit: 140,
});

export const MOTION_CLASSES = Object.freeze({
  hoverSurface:
    "transition-colors duration-150 ease-out motion-reduce:transition-none",
  buttonPress:
    "transition-transform duration-150 ease-out active:scale-[0.97] motion-reduce:transition-none motion-reduce:active:scale-100",
  rowHover:
    "transition-colors duration-150 ease-out hover:bg-accent motion-reduce:transition-none",
});

// ~keep 浮层统一动效：轻缩放 0.97→1 与淡入；reduceMotion 时返回 undefined 使 NSH 瞬时显隐。
export const POPUP_MOTION = Object.freeze({
  startStyle: () =>
    reduceMotion() ? undefined : { opacity: 0, scale: 0.97 },
  endStyle: () =>
    reduceMotion() ? undefined : { opacity: 0, scale: 0.97 },
  startClass: "opacity-0 scale-[0.97]",
  endClass: "opacity-0 scale-[0.97]",
  transitionClass:
    "transition-all duration-200 ease-out motion-reduce:transition-none",
  exitTransitionClass:
    "transition-all duration-140 ease-out motion-reduce:transition-none",
});
