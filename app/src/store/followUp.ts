// ~keep
// Follow-up 队列纯归约：队列追加/编辑/移除/首项读取与线程阻断状态判定，不直接触碰响应式信号。

import type { CasRef, ThreadStatus } from "../protocol";

export interface FollowUpItem {
  id: string;
  thread_id: string;
  content: string;
  text: string;
  idempotency_key: string;
  attachments?: CasRef[];
  created_at_ms: number;
}

export function appendFollowUp(
  queues: Readonly<Record<string, FollowUpItem[]>>,
  threadId: string,
  item: FollowUpItem,
): Record<string, FollowUpItem[]> {
  return { ...queues, [threadId]: [...(queues[threadId] ?? []), item] };
}

export function firstFollowUp(
  queues: Readonly<Record<string, FollowUpItem[]>>,
  threadId: string,
): FollowUpItem | null {
  return queues[threadId]?.[0] ?? null;
}

export function editFollowUpInQueues(
  queues: Readonly<Record<string, FollowUpItem[]>>,
  itemId: string,
  content: string,
  threadId?: string | null,
): { queues: Record<string, FollowUpItem[]>; changed: boolean } {
  if (!itemId || content.trim() === "") return { queues: { ...queues }, changed: false };
  const trimmed = content.trim();
  let changed = false;
  const next: Record<string, FollowUpItem[]> = { ...queues };
  for (const [tid, list] of Object.entries(queues)) {
    if (threadId && tid !== threadId) continue;
    if (!list.some((item) => item.id === itemId)) continue;
    next[tid] = list.map((item) =>
      item.id === itemId ? { ...item, content: trimmed, text: trimmed } : item,
    );
    changed = true;
  }
  return changed ? { queues: next, changed: true } : { queues: { ...queues }, changed: false };
}

export function removeFollowUpFromQueues(
  queues: Readonly<Record<string, FollowUpItem[]>>,
  itemId: string,
  threadId?: string | null,
): { queues: Record<string, FollowUpItem[]>; changed: boolean } {
  let changed = false;
  const next: Record<string, FollowUpItem[]> = { ...queues };
  for (const [tid, list] of Object.entries(queues)) {
    if (threadId && tid !== threadId) continue;
    if (!list.some((item) => item.id === itemId)) continue;
    next[tid] = list.filter((item) => item.id !== itemId);
    changed = true;
  }
  return changed ? { queues: next, changed: true } : { queues: { ...queues }, changed: false };
}

export function isBlockedThreadStatus(status: ThreadStatus): boolean {
  return (
    status === "waiting_decision" ||
    status === "budget_exhausted" ||
    status === "needs_recovery" ||
    status === "archived"
  );
}

export function blockedThreadMessage(status: ThreadStatus): string {
  switch (status) {
    case "waiting_decision":
      return "当前线程等待审批决策，请先处理待决策项";
    case "budget_exhausted":
      return "当前线程已触发预算/重试熔断，无法继续提交";
    case "needs_recovery":
      return "当前线程有待恢复的异常任务，请先处理恢复项";
    case "archived":
      return "当前线程已归档，无法提交输入";
    default:
      return "当前线程状态不允许提交";
  }
}
