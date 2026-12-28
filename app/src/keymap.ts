// ~keep
// 动作 ID 注册表与键位校验：所有动作以 `xylitol::` 命名，并拒绝终端保留的 Ctrl+M。

export type KeymapDispatchChannel = "action" | "composer_always" | "submit_behavior";

export interface ActionDefinition {
  id: string;
  title: string;
  description?: string;
  defaultBinding?: string | null;
  secondaryBindings?: readonly string[];
  // ~keep nsh 0.11 TUI 输入聚焦时 onAction/onKeyDown 无法拦截 Enter 系，Composer 动作必须显式走 submitBehavior 或 keymap.bind(..., { when: "always" })。
  dispatch?: KeymapDispatchChannel;
}

export const ACTION_IDS = Object.freeze({
  composerSubmit: "xylitol::composer.submit",
  composerSteer: "xylitol::composer.steer",
  composerFollowUp: "xylitol::composer.followUp",
  composerNewline: "xylitol::composer.newline",
  composerNewlineFallback: "xylitol::composer.newlineFallback",
  composerEditorModal: "xylitol::composer.editorModal",
  composerCancel: "xylitol::composer.cancel",
  composerHistoryPrev: "xylitol::composer.historyPrev",
  composerHistoryNext: "xylitol::composer.historyNext",
  commandPalette: "xylitol::command.palette",
  commandNew: "xylitol::command.new",
  commandThreads: "xylitol::command.threads",
  commandFork: "xylitol::command.fork",
  commandModel: "xylitol::command.model",
  commandCompact: "xylitol::command.compact",
  commandMcp: "xylitol::command.mcp",
  commandInspect: "xylitol::command.inspect",
  commandTheme: "xylitol::command.theme",
  commandHelp: "xylitol::command.help",
  followUpPromote: "xylitol::followUp.promote",
  followUpEdit: "xylitol::followUp.edit",
  followUpRemove: "xylitol::followUp.remove",
  toggleToolFold: "xylitol::timeline.toggleFold",
  focusCards: "xylitol::focus.cards",
  inspectTraceAndDiff: "xylitol::inspect.tab.traceAndDiff",
  inspectPayloadViewer: "xylitol::inspect.tab.payloadViewer",
  inspectCompare: "xylitol::inspect.tab.compare",
  dockToggleLeft: "xylitol::dock.toggle.left",
  dockToggleRight: "xylitol::dock.toggle.right",
  dockViewMenu: "xylitol::dock.viewMenu",
  dockNextView: "xylitol::dock.nextView",
  dockSplit: "xylitol::dock.split",
  dockMerge: "xylitol::dock.merge",
  dockMove: "xylitol::dock.move",
  surfaceToggleChecklist: "xylitol::surface.toggleChecklist",
  surfaceSubmitAction: "xylitol::surface.submitAction",
  dismiss: "xylitol::overlay.dismiss",
});

export const ACTION_PREFIX = "xylitol::";

export const ACTION_REGISTRY: readonly ActionDefinition[] = Object.freeze([
  {
    id: ACTION_IDS.composerSubmit,
    title: "提交输入",
    defaultBinding: "enter",
    dispatch: "submit_behavior",
  },
  {
    id: ACTION_IDS.composerSteer,
    title: "运行中插队（Steer）",
    description: "线程运行中按 Enter 提交为 mid-turn steer",
    defaultBinding: "enter",
    dispatch: "submit_behavior",
  },
  {
    id: ACTION_IDS.composerFollowUp,
    title: "加入 Follow-up 队列",
    description: "Alt+Enter（全终端）或 Ctrl+Enter（Kitty/CSI-u）排入 Follow-up 队列",
    defaultBinding: "alt+enter",
    secondaryBindings: ["ctrl+enter"],
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.composerNewline,
    title: "输入换行（现代终端）",
    description: "Kitty/CSI-u 终端保留 Input 原生 Shift+Enter 换行",
    defaultBinding: "shift+enter",
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.composerNewlineFallback,
    title: "输入换行（全终端兜底）",
    description: "传统终端下稳定发送 0x0A 插入换行",
    defaultBinding: "ctrl+j",
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.composerEditorModal,
    title: "打开全屏编辑弹窗",
    defaultBinding: "ctrl+g",
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.composerCancel,
    title: "分级取消",
    defaultBinding: "escape",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.composerHistoryPrev,
    title: "上一条输入历史",
    defaultBinding: "up",
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.composerHistoryNext,
    title: "下一条输入历史",
    defaultBinding: "down",
    dispatch: "composer_always",
  },
  {
    id: ACTION_IDS.commandPalette,
    title: "打开命令面板",
    defaultBinding: "mod+k",
    dispatch: "action",
  },
  { id: ACTION_IDS.commandNew, title: "新建线程", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandThreads, title: "线程列表", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandFork, title: "分叉线程", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandModel, title: "模型选择", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandCompact, title: "压缩上下文", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandMcp, title: "MCP 状态", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandInspect, title: "打开 Inspect", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandTheme, title: "切换主题", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.commandHelp, title: "帮助", defaultBinding: null, dispatch: "action" },
  {
    id: ACTION_IDS.followUpPromote,
    title: "立即插队 Follow-up",
    defaultBinding: "mod+shift+enter",
    dispatch: "action",
  },
  { id: ACTION_IDS.followUpEdit, title: "编辑 Follow-up", defaultBinding: null, dispatch: "action" },
  { id: ACTION_IDS.followUpRemove, title: "移除 Follow-up", defaultBinding: null, dispatch: "action" },
  {
    id: ACTION_IDS.toggleToolFold,
    title: "折叠/展开工具输出",
    defaultBinding: "ctrl+o",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.focusCards,
    title: "切换输入/选择模式",
    description: "默认聚焦输入框；选择模式下用 Tab / Shift+Tab 遍历交互项",
    defaultBinding: "f6",
    secondaryBindings: ["ctrl+]"],
    dispatch: "action",
  },
  {
    id: ACTION_IDS.inspectTraceAndDiff,
    title: "Inspect 轨迹与 Diff",
    defaultBinding: "alt+1",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.inspectPayloadViewer,
    title: "Inspect 载荷查看",
    defaultBinding: "alt+2",
    dispatch: "action",
  },
  { id: ACTION_IDS.inspectCompare, title: "Inspect 对比", defaultBinding: "alt+3", dispatch: "action" },
  {
    id: ACTION_IDS.dockToggleLeft,
    title: "切换左侧 Dock",
    defaultBinding: "ctrl+b",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockToggleRight,
    title: "切换右侧 Dock",
    defaultBinding: "ctrl+\\",
    // ~keep crossterm 0.29 将原始 0x1C 规范化为 Ctrl+4；实体 TTY 的 Ctrl+\ 需要该别名，Kitty / 测试按键仍走 ctrl+\。
    secondaryBindings: ["ctrl+4"],
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockViewMenu,
    title: "打开当前 Dock 视图选单",
    description: "展开当前激活 Dock 的紧凑视图网格",
    defaultBinding: "alt+v",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockNextView,
    title: "切换当前 Dock 视图",
    description: "在当前 Dock 拥有的视图列表中切换到下一个",
    defaultBinding: "alt+n",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockSplit,
    title: "当前 Dock 下方分屏",
    description: "在下方拆出当前 Dock 的下一个可用视图",
    defaultBinding: "alt+s",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockMerge,
    title: "收起当前 Dock 分屏",
    description: "合并回单栏布局",
    defaultBinding: "alt+w",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.dockMove,
    title: "当前 Dock 视图移至对侧栏",
    description: "将当前激活视图移到对侧栏首位并激活",
    defaultBinding: "alt+m",
    dispatch: "action",
  },
  {
    id: ACTION_IDS.surfaceToggleChecklist,
    title: "切换清单项",
    defaultBinding: null,
    dispatch: "action",
  },
  {
    id: ACTION_IDS.surfaceSubmitAction,
    title: "提交 Surface 动作",
    defaultBinding: null,
    dispatch: "action",
  },
  { id: ACTION_IDS.dismiss, title: "关闭浮层", defaultBinding: "escape", dispatch: "action" },
]);

export const RESERVED_KEYBINDINGS: readonly string[] = Object.freeze(["ctrl+m"]);

export interface KeybindingValidation {
  valid: boolean;
  normalized: string;
  reason?: string;
}

export interface KeymapBinding {
  actionId: string;
  binding: string;
  when?: string;
}

export interface KeymapValidationError {
  actionId?: string;
  binding: string;
  reason: string;
}

export interface KeymapValidationResult {
  valid: boolean;
  errors: KeymapValidationError[];
}

const MODIFIER_ALIASES: Record<string, string> = {
  control: "ctrl",
  ctrl: "ctrl",
  shift: "shift",
  alt: "alt",
  option: "alt",
  meta: "meta",
  cmd: "mod",
  command: "mod",
  mod: "mod",
};

const ALLOWED_MODIFIERS = new Set(["ctrl", "shift", "alt", "meta", "mod"]);

export function normalizeKeybinding(binding: string): string {
  const parts = binding
    .trim()
    .toLowerCase()
    .split("+")
    .map((part) => part.trim())
    .filter((part) => part.length > 0)
    .map((part) => MODIFIER_ALIASES[part] ?? part);
  return parts.join("+");
}

export function isReservedKeybinding(binding: string): boolean {
  return RESERVED_KEYBINDINGS.includes(normalizeKeybinding(binding));
}

export function validateKeybinding(binding: string): KeybindingValidation {
  const normalized = normalizeKeybinding(binding);
  if (!normalized) {
    return { valid: false, normalized, reason: "键位不能为空" };
  }
  if (RESERVED_KEYBINDINGS.includes(normalized)) {
    return {
      valid: false,
      normalized,
      reason: `键位 ${normalized} 被终端保留（控制字符别名），禁止绑定`,
    };
  }
  const parts = normalized.split("+");
  if (parts.some((part) => part.length === 0)) {
    return { valid: false, normalized, reason: "键位格式非法" };
  }
  const modifiers = parts.slice(0, -1);
  const key = parts[parts.length - 1];
  if (modifiers.some((modifier) => !ALLOWED_MODIFIERS.has(modifier))) {
    return { valid: false, normalized, reason: `不支持的修饰键：${modifiers.join("+")}` };
  }
  if (!key || ALLOWED_MODIFIERS.has(key)) {
    return { valid: false, normalized, reason: "键位缺少主键" };
  }
  return { valid: true, normalized };
}

export const validateBinding = validateKeybinding;
export const normalizeBinding = normalizeKeybinding;
export const isValidKeybinding = (binding: string): boolean => validateKeybinding(binding).valid;
export const isReservedBinding = isReservedKeybinding;

export function assertValidKeybinding(binding: string): string {
  const result = validateKeybinding(binding);
  if (!result.valid) {
    throw new Error(result.reason ?? `invalid keybinding: ${binding}`);
  }
  return result.normalized;
}

export function validateActionId(actionId: string): boolean {
  return (
    typeof actionId === "string" &&
    actionId.startsWith(ACTION_PREFIX) &&
    ACTION_REGISTRY.some((action) => action.id === actionId)
  );
}

export function getAction(actionId: string): ActionDefinition | undefined {
  return ACTION_REGISTRY.find((action) => action.id === actionId);
}

export function validateKeymapBindings(
  bindings: readonly KeymapBinding[],
): KeymapValidationResult {
  const errors: KeymapValidationError[] = [];
  for (const entry of bindings) {
    if (!validateActionId(entry.actionId)) {
      errors.push({
        actionId: entry.actionId,
        binding: entry.binding,
        reason: `未注册的动作 ID：${entry.actionId}`,
      });
    }
    const validation = validateKeybinding(entry.binding);
    if (!validation.valid) {
      errors.push({
        actionId: entry.actionId,
        binding: entry.binding,
        reason: validation.reason ?? "键位非法",
      });
    }
  }
  return { valid: errors.length === 0, errors };
}

export function defaultKeymapBindings(): KeymapBinding[] {
  const rows: KeymapBinding[] = [];
  for (const action of ACTION_REGISTRY) {
    if (action.defaultBinding) {
      rows.push({
        actionId: action.id,
        binding: action.defaultBinding,
        when: action.dispatch === "composer_always" ? "always" : undefined,
      });
    }
    for (const secondary of action.secondaryBindings ?? []) {
      rows.push({
        actionId: action.id,
        binding: secondary,
        when: action.dispatch === "composer_always" ? "always" : undefined,
      });
    }
  }
  return rows;
}

export function composerAlwaysActions(): readonly ActionDefinition[] {
  return ACTION_REGISTRY.filter((action) => action.dispatch === "composer_always");
}
