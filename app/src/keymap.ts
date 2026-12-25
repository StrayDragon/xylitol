// ~keep
// 动作 ID 注册表与键位校验：所有动作以 `xylitol::` 命名，并拒绝终端保留的 Ctrl+M / Ctrl+G。

export interface ActionDefinition {
  id: string;
  title: string;
  description?: string;
  defaultBinding?: string | null;
}

export const ACTION_IDS = Object.freeze({
  composerSubmit: "xylitol::composer.submit",
  composerSteer: "xylitol::composer.steer",
  composerFollowUp: "xylitol::composer.followUp",
  composerNewline: "xylitol::composer.newline",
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
  inspectTraceAndDiff: "xylitol::inspect.tab.traceAndDiff",
  inspectPayloadViewer: "xylitol::inspect.tab.payloadViewer",
  inspectCompare: "xylitol::inspect.tab.compare",
  dockToggleLeft: "xylitol::dock.toggle.left",
  dockToggleRight: "xylitol::dock.toggle.right",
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
  },
  {
    id: ACTION_IDS.composerSteer,
    title: "运行中插队（Steer）",
    description: "线程运行中按 Enter 提交为 mid-turn steer",
    defaultBinding: "enter",
  },
  {
    id: ACTION_IDS.composerFollowUp,
    title: "加入 Follow-up 队列",
    description: "Alt+Enter 或 Ctrl+Enter 将输入排入当前线程的 Follow-up 队列",
    defaultBinding: "alt+enter",
  },
  {
    id: ACTION_IDS.composerNewline,
    title: "输入换行",
    defaultBinding: "shift+enter",
  },
  {
    id: ACTION_IDS.composerCancel,
    title: "分级取消",
    defaultBinding: "escape",
  },
  {
    id: ACTION_IDS.composerHistoryPrev,
    title: "上一条输入历史",
    defaultBinding: "up",
  },
  {
    id: ACTION_IDS.composerHistoryNext,
    title: "下一条输入历史",
    defaultBinding: "down",
  },
  {
    id: ACTION_IDS.commandPalette,
    title: "打开命令面板",
    defaultBinding: "mod+k",
  },
  { id: ACTION_IDS.commandNew, title: "新建线程", defaultBinding: null },
  { id: ACTION_IDS.commandThreads, title: "线程列表", defaultBinding: null },
  { id: ACTION_IDS.commandFork, title: "分叉线程", defaultBinding: null },
  { id: ACTION_IDS.commandModel, title: "模型选择", defaultBinding: null },
  { id: ACTION_IDS.commandCompact, title: "压缩上下文", defaultBinding: null },
  { id: ACTION_IDS.commandMcp, title: "MCP 状态", defaultBinding: null },
  { id: ACTION_IDS.commandInspect, title: "打开 Inspect", defaultBinding: null },
  { id: ACTION_IDS.commandTheme, title: "切换主题", defaultBinding: null },
  { id: ACTION_IDS.commandHelp, title: "帮助", defaultBinding: null },
  {
    id: ACTION_IDS.followUpPromote,
    title: "立即插队 Follow-up",
    defaultBinding: "shift+enter",
  },
  { id: ACTION_IDS.followUpEdit, title: "编辑 Follow-up", defaultBinding: null },
  { id: ACTION_IDS.followUpRemove, title: "移除 Follow-up", defaultBinding: null },
  {
    id: ACTION_IDS.inspectTraceAndDiff,
    title: "Inspect 轨迹与 Diff",
    defaultBinding: null,
  },
  {
    id: ACTION_IDS.inspectPayloadViewer,
    title: "Inspect 载荷查看",
    defaultBinding: null,
  },
  { id: ACTION_IDS.inspectCompare, title: "Inspect 对比", defaultBinding: null },
  { id: ACTION_IDS.dockToggleLeft, title: "切换左侧 Dock", defaultBinding: null },
  { id: ACTION_IDS.dockToggleRight, title: "切换右侧 Dock", defaultBinding: null },
  {
    id: ACTION_IDS.surfaceToggleChecklist,
    title: "切换清单项",
    defaultBinding: null,
  },
  {
    id: ACTION_IDS.surfaceSubmitAction,
    title: "提交 Surface 动作",
    defaultBinding: null,
  },
  { id: ACTION_IDS.dismiss, title: "关闭浮层", defaultBinding: "escape" },
]);

export const RESERVED_KEYBINDINGS: readonly string[] = Object.freeze(["ctrl+m", "ctrl+g"]);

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
    if (!action.defaultBinding) continue;
    rows.push({ actionId: action.id, binding: action.defaultBinding });
  }
  return rows;
}
