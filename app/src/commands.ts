// ~keep
// V1.0 命令目录：纯数据与解析函数，供命令面板与补全复用，不依赖任何 UI 组件。

import { filterCompletions } from "./selectors";

export interface CommandDefinition {
  id: string;
  name: string;
  aliases: readonly string[];
  description: string;
  usage?: string;
  category: "thread" | "model" | "inspect" | "ui" | "help";
}

export const COMMANDS: readonly CommandDefinition[] = Object.freeze([
  {
    id: "new",
    name: "/new",
    aliases: [],
    description: "新建线程",
    usage: "/new [title]",
    category: "thread",
  },
  {
    id: "threads",
    name: "/threads",
    aliases: [],
    description: "查看与切换线程",
    category: "thread",
  },
  {
    id: "fork",
    name: "/fork",
    aliases: [],
    description: "从当前线程分叉新线程",
    usage: "/fork [title]",
    category: "thread",
  },
  {
    id: "model",
    name: "/model",
    aliases: [],
    description: "查看模型列表并切换模型与思考强度",
    usage: "/model [model_id] [reasoning_effort]",
    category: "model",
  },
  {
    id: "compact",
    name: "/compact",
    aliases: [],
    description: "压缩当前上下文",
    usage: "/compact [instructions]",
    category: "model",
  },
  {
    id: "mcp",
    name: "/mcp",
    aliases: [],
    description: "查看 MCP 服务器状态",
    category: "inspect",
  },
  {
    id: "inspect",
    name: "/inspect",
    aliases: ["/debug"],
    description: "打开轨迹、载荷与对比工作视图",
    usage: "/inspect [traceAndDiff|payloadViewer|compare]",
    category: "inspect",
  },
  {
    id: "theme",
    name: "/theme",
    aliases: [],
    description: "切换亮暗主题",
    usage: "/theme [light|dark|system]",
    category: "ui",
  },
  {
    id: "dock",
    name: "/dock",
    aliases: [],
    description: "Dock 布局：切换视图、分屏、合并与跨栏移动",
    usage: "/dock <view|split|merge|move|menu> [view]",
    category: "ui",
  },
  {
    id: "split",
    name: "/split",
    aliases: [],
    description: "在当前 Dock 下方分屏",
    usage: "/split [view]",
    category: "ui",
  },
  {
    id: "merge",
    name: "/merge",
    aliases: [],
    description: "收起当前 Dock 分屏，回到单栏",
    category: "ui",
  },
  {
    id: "help",
    name: "/help",
    aliases: [],
    description: "列出全部命令与快捷键",
    category: "help",
  },
]);

export const COMMAND_CATALOG = COMMANDS;

export function listCommands(): readonly CommandDefinition[] {
  return COMMANDS;
}

export function findCommand(input: string): CommandDefinition | null {
  const trimmed = input.trim();
  if (!trimmed) return null;
  const token = trimmed.split(/\s+/)[0].toLowerCase();
  for (const command of COMMANDS) {
    if (command.name.toLowerCase() === token) return command;
    if (command.aliases.some((alias) => alias.toLowerCase() === token)) return command;
  }
  return null;
}

export function commandArguments(input: string): string[] {
  const trimmed = input.trim();
  if (!trimmed) return [];
  return trimmed.split(/\s+/).slice(1);
}

export function commandCompletions(query: string): CommandDefinition[] {
  return filterCompletions(
    "command",
    query,
    COMMANDS.map((command) => ({
      name: command.name,
      label: command.name,
      description: command.description,
      aliases: command.aliases,
      value: command.id,
    })),
  ).map((item) => COMMANDS.find((command) => command.id === item.value) as CommandDefinition);
}
