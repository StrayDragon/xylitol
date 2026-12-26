// ~keep
// XState v5 纯转换子集唯一打包入口：仅导出无 actor、零副作用、与 NSH Signal 原生兼容的纯状态机 API。

export {
  and,
  assign,
  createMachine,
  initialTransition,
  not,
  setup,
  stateIn,
  transition,
} from "xstate";
