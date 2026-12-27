// ~keep
// Dock/顶栏/尾栏交互一致化回归：入口与快捷键、当前页跨栏移动、显式关闭、能力回落与打开意图保留。

import { expect, open, test, type App } from "nsh/test";
import { byId } from "../../ui";
import { ACTION_IDS } from "../../keymap";
import { COMPOSER_IDS } from "../Composer";
import { DOCK_IDS } from "../DockContainer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { FOOTER_IDS } from "../Footer";
import { TOP_TABS_IDS } from "../TopTabs";
import { OVERLAY_IDS } from "../overlays/ids";
import { shortcutLabel } from "../shortcutLabel";

async function enterConversation(app: App): Promise<void> {
  await app.waitFor(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
}

async function openDockViaPalette(
  app: App,
  widgetId: string,
): Promise<void> {
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock(widgetId)));
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.commandPalette)));
}

test("Dock 入口：GUI 极简顶栏独立开关与 Inspect 入口，TUI C5 尾栏提示快捷键", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.waitFor(byId(EMPTY_STATE_IDS.root));

  if (!app.shows(byId(TOP_TABS_IDS.minimal))) {
    expect(app.shows(byId(TOP_TABS_IDS.minimal))).toBe(false);
    expect(app.shows(byId(TOP_TABS_IDS.root))).toBe(false);
    expect(app.shows(byId(FOOTER_IDS.dockHints))).toBe(true);
    const hints = app.texts(byId(FOOTER_IDS.dockHints)).join(" ");
    expect(hints).toContain(`${shortcutLabel("ctrl+b")} 左栏`);
    expect(hints).toContain(`${shortcutLabel("ctrl+\\")} 右栏`);

    await app.keyboard.press("ctrl+b");
    await app.waitFor(byId(DOCK_IDS.root("left")));
    expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);
    await app.keyboard.press("ctrl+4");
    await app.waitFor(byId(DOCK_IDS.root("right")));
    expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
    await app.keyboard.press("ctrl+\\");
    await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
    await app.keyboard.press("ctrl+4");
    await app.waitFor(byId(DOCK_IDS.root("right")));
    expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);

    await app.keyboard.press("mod+k");
    await app.waitFor(byId(OVERLAY_IDS.commandPalette));
    await app.press(byId(OVERLAY_IDS.paletteShortcutsToggle));
    await app.waitFor(byId(OVERLAY_IDS.paletteShortcutInput));
    await app.press(byId(OVERLAY_IDS.paletteAction(ACTION_IDS.dockToggleRight)));
    await app.type(byId(OVERLAY_IDS.paletteShortcutInput), "ctrl+shift+r");
    await app.press(byId(OVERLAY_IDS.paletteShortcutSave));
    expect(app.texts().some((text) => text.includes("已更新"))).toBe(true);
    await app.keyboard.press("escape");
    await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.commandPalette)));
    const reboundHints = app.texts(byId(FOOTER_IDS.dockHints)).join(" ");
    expect(reboundHints).toContain(`${shortcutLabel("ctrl+shift+r")} 右栏`);
    expect(reboundHints).not.toContain(`${shortcutLabel("ctrl+\\")} 右栏`);
    await app.keyboard.press("ctrl+shift+r");
    await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  } else {
    expect(app.shows(byId(TOP_TABS_IDS.minimal))).toBe(true);
    const minimalHeader = app.layout(byId(TOP_TABS_IDS.minimal));
    expect(minimalHeader).not.toBeNull();
    expect(minimalHeader!.y).toBe(0);
    expect(minimalHeader!.height).toBe(16);
    expect(app.shows(byId(TOP_TABS_IDS.root))).toBe(false);
    expect(app.shows(byId(TOP_TABS_IDS.dockLeft))).toBe(true);
    expect(app.shows(byId(TOP_TABS_IDS.dockRight))).toBe(true);
    expect(app.shows(byId(TOP_TABS_IDS.inspectEntry))).toBe(true);
    expect(app.shows(byId(FOOTER_IDS.dockHints))).toBe(false);

    await app.press(byId(TOP_TABS_IDS.dockLeft));
    await app.waitFor(byId(DOCK_IDS.root("left")));
    expect(app.accessibility(byId(TOP_TABS_IDS.dockLeft))?.selected).toBe(true);
    await app.press(byId(TOP_TABS_IDS.dockRight));
    await app.waitFor(byId(DOCK_IDS.root("right")));
    expect(app.accessibility(byId(TOP_TABS_IDS.dockRight))?.selected).toBe(true);

    await app.press(byId(TOP_TABS_IDS.dockLeft));
    await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
    expect(app.accessibility(byId(TOP_TABS_IDS.dockLeft))?.selected).toBe(false);
    expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);

    await app.press(byId(TOP_TABS_IDS.inspectEntry));
    await app.waitFor(byId(TOP_TABS_IDS.root));
    expect(app.shows(byId(TOP_TABS_IDS.minimal))).toBe(false);
    expect(app.texts(byId(TOP_TABS_IDS.root)).join(" ")).toContain("轨迹与变更");
  }
  app.dispose();
});

test("Dock 跨栏移动当前页：左栏移至右栏、右栏移至左栏，关闭仅显式收起", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);

  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.texts(byId(DOCK_IDS.root("left"))).join(" ")).toContain("移至右栏");
  await app.press(byId(DOCK_IDS.move("left")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Threads");
  expect(app.texts(byId(DOCK_IDS.root("right"))).join(" ")).toContain("移至左栏");
  expect(app.texts(byId(DOCK_IDS.root("right"))).join(" ")).not.toContain("btw");

  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.texts(byId(DOCK_IDS.title("left"))).join("")).toContain("Threads");

  await openDockViaPalette(app, "inspectSummary");
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.press(byId(DOCK_IDS.move("left")));
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.title("left"))).join("").includes("Inspect 摘要"),
  );
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Threads");

  await app.press(byId(DOCK_IDS.close("left")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  await app.press(byId(DOCK_IDS.close("right")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  app.dispose();
});

test("Dock 能力回落与打开意图：空间不足打开 C7c / Inspect，恢复可见后恢复 Dock", async () => {
  let app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.waitFor(byId(EMPTY_STATE_IDS.root));
  if (!app.shows(byId(TOP_TABS_IDS.minimal))) {
    app.dispose();
    app = await open("../../../App.tsx", { width: 600, height: 640 });
    await app.waitFor(byId(EMPTY_STATE_IDS.root));
    await app.keyboard.press("ctrl+b");
    await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
    expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
    await app.keyboard.press("escape");
    await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.threadsAndMcp)));
    await app.keyboard.press("ctrl+\\");
    await app.waitFor(byId(TOP_TABS_IDS.root));
    expect(app.texts(byId(TOP_TABS_IDS.root)).join(" ")).toContain("轨迹与变更");
    app.dispose();
    return;
  }

  await app.press(byId(TOP_TABS_IDS.dockLeft));
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.accessibility(byId(TOP_TABS_IDS.dockLeft))?.selected).toBe(true);

  await app.setViewport(600, 640);
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
  expect(app.accessibility(byId(TOP_TABS_IDS.dockLeft))?.selected).toBe(false);
  await app.press(byId(TOP_TABS_IDS.dockLeft));
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.threadsAndMcp)));

  await app.setViewport(1600, 900);
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);

  await app.setViewport(600, 640);
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
  await app.press(byId(TOP_TABS_IDS.dockRight));
  await app.waitFor(byId(TOP_TABS_IDS.root));
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(false);
  expect(app.texts(byId(TOP_TABS_IDS.root)).join(" ")).toContain("轨迹与变更");
  app.dispose();
});
