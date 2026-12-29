// ~keep
// Dock 布局本地持久化：仅保存用户意图与布局比例，不保存派生可见性；读写统一经 Storage 并全程 try/catch，损坏快照安全回落默认。

import { Storage } from "nsh";
import {
  normalizeDocks,
  type DockSlot,
  type DocksState,
} from "../dockLayout";

export const DOCK_LAYOUT_STORAGE_KEY = "xylitol.dock.layout";

interface PersistedDockLayout {
  version: 1;
  left: unknown;
  right: unknown;
}

function serializeSlot(slot: DockSlot) {
  return {
    openIntent: slot.openIntent,
    widthRatio: slot.widthRatio,
    group: {
      views: slot.group.views.map((view) => view.id),
      primary: slot.group.primary?.id ?? null,
      split: slot.group.split?.id ?? null,
      splitRatio: slot.group.splitRatio,
    },
  };
}

export function serializeDockLayout(docks: DocksState): string {
  const payload: PersistedDockLayout = {
    version: 1,
    left: serializeSlot(docks.left),
    right: serializeSlot(docks.right),
  };
  return JSON.stringify(payload);
}

export function deserializeDockLayout(raw: string | null): DocksState | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return null;
    const source = parsed as { version?: unknown; left?: unknown; right?: unknown };
    if (source.version !== 1) return null;
    return normalizeDocks({
      left: source.left as DocksState["left"],
      right: source.right as DocksState["right"],
    });
  } catch {
    return null;
  }
}

export async function loadPersistedDockLayout(): Promise<DocksState | null> {
  try {
    const raw = await Storage.getItem(DOCK_LAYOUT_STORAGE_KEY);
    return deserializeDockLayout(raw);
  } catch {
    return null;
  }
}

export async function savePersistedDockLayout(docks: DocksState): Promise<void> {
  try {
    await Storage.setItem(DOCK_LAYOUT_STORAGE_KEY, serializeDockLayout(docks));
  } catch {
    // ~keep 存储配额或平台拒绝时静默降级，布局继续在当前会话生效。
  }
}
