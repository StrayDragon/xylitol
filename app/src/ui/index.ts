// ~keep
// UI Foundation 统一出口：Feature Views 仅从此入口导入基础控件、Token、动效、跨端图标与事件护栏，禁止直调 nsh/base 交互控件。

export { Badge, type UiBadgeProps } from "./Badge";
export { Button, type ButtonSize, type ButtonVariant, type UiButtonProps } from "./Button";
export { Checkbox, type UiCheckboxProps } from "./Checkbox";
export { CollapsibleRow, type UiCollapsibleRowProps } from "./CollapsibleRow";
export { DataTable, type UiDataTableProps } from "./DataTable";
export { Dialog, type UiDialogProps } from "./Dialog";
export {
  createInputAnchorHandle,
  FloatingOverlay,
  INPUT_ANCHOR_CONTEXT,
  type FloatingOverlayProps,
  type InputAnchorHandle,
} from "./FloatingOverlay";
export {
  DiffCodeView,
  diffLayoutForCols,
  type UiDiffCodeViewProps,
} from "./DiffCodeView";
export { EditorView, type EditorSearch, type UiEditorProps } from "./EditorView";
export { FacetSurface, type FacetElevation, type FacetSurfaceProps } from "./FacetSurface";
export {
  GridViewMenu,
  type UiGridViewMenuProps,
  type UiGridViewMenuItem,
} from "./GridViewMenu";
export { Icon, type IconSize, type UiIconProps } from "./Icon";
export {
  DEFAULT_ICON_TIER,
  ICON_TABLES,
  icon,
  type IconName,
  type IconTier,
} from "./icons";
export { Input, type UiInputProps } from "./Input";
export { Link, type UiLinkProps } from "./Link";
export { MarkdownView, type UiMarkdownViewProps } from "./MarkdownView";
export { Menu, type UiMenuItem, type UiMenuProps } from "./Menu";
export { MOTION_CLASSES, MOTION_DURATION_MS } from "./motion";
export { Radio, RadioGroup, type UiRadioGroupProps, type UiRadioProps } from "./RadioGroup";
export { ResizeHandle, type UiResizeHandleProps } from "./ResizeHandle";
export { safeAsyncHandler, safeHandler, type HandlerErrorSink } from "./safe";
export {
  SelectableList,
  type SelectableListItemState,
  type UiSelectableListProps,
} from "./SelectableList";
export { Tabs, type UiTabItem, type UiTabsProps } from "./Tabs";
export { byId, type TestId } from "./testIds";
export {
  ToastOverlay,
  type PersistentNotice,
  type ToastOverlayProps,
} from "./ToastOverlay";
export { TREE_IDS, TreeView, type TreeItem, type UiTreeProps } from "./TreeView";
export {
  LAYOUT,
  SURFACE_CLASSES,
  TONE_CLASSES,
  chromeBarHeightPt,
  colsFromPoints,
  visibleMainCols,
  type SemanticTone,
  type ToneClasses,
} from "./tokens";
