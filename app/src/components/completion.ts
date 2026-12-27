// ~keep
// 输入补全行构建：Composer 与 EmptyState 共用，统一 / @ $ 三类候选的展示、采纳与类型信息。

import { COMMANDS } from "../commands";
import { localMediaContentType, type ProjectFileEntry, type SkillSummary } from "../protocol";
import { filterCompletions } from "../selectors";
import type { IconName, SemanticTone } from "../ui";

export interface CompletionRow {
  key: string;
  label: string;
  description: string;
  tone: SemanticTone;
  accept: string;
  filePath?: string;
}

export function tokenFromDraft(draft: string): string {
  // ~keep 全角/CJK 标点视为词边界，支持「：@文件」这类紧贴标点的补全触发。
  const match = /(?:^|[\s\u3000-\u303f\uff00-\uffef])([/@$][^\s]*)$/.exec(draft);
  return match ? match[1] : "";
}

export function applyCompletion(draft: string, accept: string): string {
  const match = /(?:^|[\s\u3000-\u303f\uff00-\uffef])([/@$][^\s]*)$/.exec(draft);
  if (!match) return draft;
  const start = draft.length - match[1].length;
  return `${draft.slice(0, start)}${accept}`;
}

export function completionIcon(tone: SemanticTone): IconName {
  if (tone === "success") return "file";
  if (tone === "skill") return "skill";
  return "prompt";
}

export function completionKindLabel(tone: SemanticTone): string {
  if (tone === "success") return "文件";
  if (tone === "skill") return "技能";
  return "命令";
}

export function completionRowsFor(
  draft: string,
  files: readonly ProjectFileEntry[],
  skills: readonly SkillSummary[],
): CompletionRow[] {
  const token = tokenFromDraft(draft);
  if (!token) return [];
  const trigger = token[0];
  if (trigger === "/") {
    return filterCompletions("command", token, COMMANDS).map((command) => ({
      key: command.id,
      label: command.name,
      description: command.description,
      tone: "primary" as SemanticTone,
      accept: `${command.name} `,
    }));
  }
  if (trigger === "@") {
    return filterCompletions("file", token, files).map((file) => ({
      key: file.path,
      label: `@${file.path}`,
      description: localMediaContentType(file.path) ? "媒体文件 · 采纳即附加" : "文件",
      tone: "success" as SemanticTone,
      accept: `@${file.path} `,
      filePath: file.path,
    }));
  }
  if (trigger === "$") {
    return filterCompletions("skill", token, skills).map((skill) => ({
      key: skill.name,
      label: `$${skill.name}`,
      description: (skill.description ?? "").split("\n")[0] ?? "",
      tone: "skill" as SemanticTone,
      accept: `$${skill.name} `,
    }));
  }
  return [];
}
