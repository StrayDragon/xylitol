// ~keep
// 快捷键平台化显示单源：统一经 keymap.label 输出 macOS ⌘/⌥ 与 Linux Ctrl/Alt，避免各组件各自拼接。

import { keymap } from "nsh";

export function shortcutLabel(binding: string): string {
  try {
    return keymap.label(binding);
  } catch {
    return binding;
  }
}
