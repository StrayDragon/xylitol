// ~keep
// Composer/EmptyState 共用的草稿补全、提交与历史控制器：统一消费 store 草稿与命令解析，避免 S1/S2 双实现漂移。

import { computed, effect, signal } from "nsh";
import { commandArguments, findCommand } from "../commands";
import { localMediaContentType } from "../protocol";
import type { AppStore } from "../store";
import {
  type CompletionRow,
  applyCompletion,
  completionRowsFor,
  tokenFromDraft,
} from "./completion";
import { runCommand } from "./commandRunner";

export interface CompletionWindow {
  start: number;
  rows: CompletionRow[];
}

export function completionWindow(
  rows: readonly CompletionRow[],
  selected: number,
  maxRows: number,
): CompletionWindow {
  const limit = Math.max(1, maxRows);
  if (rows.length <= limit) return { start: 0, rows: [...rows] };
  const clamped = Math.min(Math.max(selected, 0), rows.length - 1);
  const half = Math.floor(limit / 2);
  const start = Math.max(0, Math.min(clamped - half, rows.length - limit));
  return { start, rows: rows.slice(start, start + limit) };
}

export function useComposerCompletion(store: AppStore) {
  const completionIndex = signal(0);
  const dismissedToken = signal("");
  const completionRows = computed<CompletionRow[]>(() =>
    completionRowsFor(
      store.composerDraft(),
      store.completionFiles(),
      store.completionSkills(),
    ),
  );

  let previousOverlay = "none";
  effect(() => {
    const draft = store.composerDraft();
    const token = tokenFromDraft(draft);
    const overlay = store.nav().overlay;
    if (previousOverlay === "completion" && overlay === "none" && token) {
      dismissedToken.set(token);
    }
    previousOverlay = overlay;
    if (!token) {
      if (dismissedToken() !== "") dismissedToken.set("");
      if (overlay === "completion") store.dispatchNav({ type: "CLOSE_OVERLAY" });
      return;
    }
    if (token.startsWith("@")) {
      void store.listProjectFiles(token.slice(1));
    } else if (token.startsWith("$")) {
      void store.listSkills();
    }
    if (overlay === "none" && dismissedToken() !== token) {
      store.dispatchNav({ type: "OPEN_OVERLAY", kind: "completion" });
    }
  });

  let lastCompletionToken = "";
  effect(() => {
    const token = tokenFromDraft(store.composerDraft());
    if (token !== lastCompletionToken) {
      lastCompletionToken = token;
      completionIndex.set(0);
    }
  });

  effect(() => {
    const rows = completionRows();
    const index = completionIndex();
    if (rows.length === 0) {
      if (index !== 0) completionIndex.set(0);
    } else if (index >= rows.length) {
      completionIndex.set(0);
    }
  });

  const acceptSelection = () => {
    if (store.nav().overlay !== "completion") return;
    const rows = completionRows();
    if (rows.length === 0) return;
    const index = Math.min(Math.max(completionIndex(), 0), rows.length - 1);
    const row = rows[index];
    const threadId = store.thread().thread_id;
    const generation = store.composerGeneration();
    store.setComposerDraft(
      applyCompletion(store.composerDraft(), row.accept),
    );
    store.requestComposerFocus();
    if (
      row.filePath &&
      localMediaContentType(row.filePath) &&
      store.transport.mode !== "web-ws"
    ) {
      void store.attachLocalFile(row.filePath, threadId, generation);
    }
  };

  const moveSelection = (delta: number) => {
    const rows = completionRows();
    if (rows.length === 0) return;
    completionIndex.set(
      (completionIndex() + delta + rows.length) % rows.length,
    );
  };

  return {
    completionRows,
    completionIndex,
    acceptSelection,
    moveSelection,
    setCompletionIndex: (index: number) => completionIndex.set(index),
  };
}

export function submitComposerDraft(store: AppStore, raw: string): void {
  if (store.isReadOnly()) return;
  const chips = store.composerPasteChips().map((chip) => chip.text.trim());
  const draft = raw.trim();
  const content = [...chips, draft].filter((part) => part.length > 0).join("\n").trim();
  if (!content) return;
  const command = findCommand(content);
  if (command) {
    store.pushComposerHistory(content);
    store.clearComposerDraft();
    runCommand(store, command, commandArguments(content));
    return;
  }
  const attachments = store.composerAttachments();
  const capturedGeneration = store.composerGeneration();
  const capturedThreadId = store.thread().thread_id;
  void store.submit(content, attachments.length > 0 ? attachments : undefined).then((ok) => {
    if (!ok) return;
    store.pushComposerHistory(content);
    if (
      store.thread().thread_id === capturedThreadId &&
      store.composerGeneration() === capturedGeneration
    ) {
      store.clearComposerDraft();
    }
    store.dispatchNav({ type: "SUBMIT_PROMPT" });
  });
}

export function useComposerHistory(store: AppStore) {
  const historyIndex = signal(-1);
  const pendingDraft = signal("");

  effect(() => {
    if (store.composerDraft() === "") historyIndex.set(-1);
  });

  const navigateHistory = (direction: -1 | 1) => {
    const history = store.composerHistory().filter((item) => item.trim().length > 0);
    if (history.length === 0) return;
    let index = historyIndex();
    if (direction < 0) {
      if (index < 0) {
        pendingDraft.set(store.composerDraft());
        index = history.length - 1;
      } else if (index > 0) {
        index -= 1;
      }
      historyIndex.set(index);
      store.setComposerDraft(history[index]);
      return;
    }
    if (index < 0) return;
    if (index >= history.length - 1) {
      historyIndex.set(-1);
      const pending = pendingDraft();
      pendingDraft.set("");
      store.setComposerDraft(pending);
      return;
    }
    index += 1;
    historyIndex.set(index);
    store.setComposerDraft(history[index]);
  };

  const insertNewline = () => {
    historyIndex.set(-1);
    store.setComposerDraft(`${store.composerDraft()}\n`);
  };

  const resetHistory = () => {
    historyIndex.set(-1);
    pendingDraft.set("");
  };

  return { navigateHistory, insertNewline, resetHistory };
}
