// ~keep
// Dock/顶栏/尾栏交互一致化回归：入口与快捷键、pages 归属与跨栏移动、多页签溢出菜单、可拖拽/键盘分隔条、显式关闭、能力回落与打开意图保留。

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

    await app.press(byId(FOOTER_IDS.dockRightToggle));
    await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
    await app.press(byId(FOOTER_IDS.dockLeftToggle));
    await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
    await app.press(byId(FOOTER_IDS.dockLeftToggle));
    await app.waitFor(byId(DOCK_IDS.root("left")));
    // ~keep 恢复右栏打开，后续重绑快捷键的关闭断言以「打开态」为前置。
    await app.press(byId(FOOTER_IDS.dockRightToggle));
    await app.waitFor(byId(DOCK_IDS.root("right")));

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

test("Dock 跨栏移动当前页：插入目标栏首位并打开目标栏，源栏非空保留并选相邻页，关闭仅显式收起", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);

  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.texts(byId(DOCK_IDS.title("left"))).join("")).toContain("Threads");
  expect(app.texts(byId(DOCK_IDS.root("left"))).join(" ")).toContain("移至右栏");
  await app.press(byId(DOCK_IDS.move("left")));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Threads");
  expect(app.texts(byId(DOCK_IDS.root("right"))).join(" ")).toContain("移至左栏");
  // ~keep 源栏仍有页面：保留打开并选中相邻页。
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);
  expect(app.texts(byId(DOCK_IDS.title("left"))).join("")).toContain("MCP & Skills");

  await app.press(byId(DOCK_IDS.move("right")));
  expect(app.texts(byId(DOCK_IDS.title("left"))).join("")).toContain("Threads");
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);

  await openDockViaPalette(app, "inspectSummary");
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Inspect 摘要");

  await app.press(byId(DOCK_IDS.close("left")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  await app.press(byId(DOCK_IDS.close("right")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  app.dispose();
});

test("Dock 多页签溢出：可见页签按可用宽度测量，更多(N) 菜单可点选当前页", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);

  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  // ~keep 默认 3 页在默认宽度内全部可见时不出溢出菜单。
  expect(app.shows(byId(DOCK_IDS.more("left")))).toBe(false);

  await app.press(byId(DOCK_IDS.move("left")));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Threads");
  expect(app.shows(byId(DOCK_IDS.more("right")))).toBe(true);
  expect(app.texts(byId(DOCK_IDS.more("right"))).join("")).toContain("更多(");
  expect(app.shows(byId(DOCK_IDS.widget("right", "activeSurface")))).toBe(false);

  await app.press(byId(DOCK_IDS.more("right")));
  await app.press(byId(DOCK_IDS.moreItem("inspectSummary")));
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.title("right"))).join("").includes("Inspect 摘要"),
  );
  expect(app.accessibility(byId(DOCK_IDS.widget("right", "threads")))?.selected).toBe(false);
  app.dispose();
});

test("命令面板接管关闭栏中的页签：仅移动目标页并打开目标栏", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);

  await openDockViaPalette(app, "inspectSummary");
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("Inspect 摘要");

  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.texts(byId(DOCK_IDS.title("left"))).join("")).toContain("Inspect 摘要");
  expect(app.texts(byId(DOCK_IDS.title("right"))).join("")).toContain("活跃卡片");

  const isTerminal = !app.shows(byId(TOP_TABS_IDS.minimal));
  await app.press(
    byId(isTerminal ? FOOTER_IDS.dockLeftToggle : TOP_TABS_IDS.dockLeft),
  );
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));

  await openDockViaPalette(app, "inspectSummary");
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.title("right"))).join("").includes("Inspect 摘要"),
  );
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  app.dispose();
});

test("Dock 内侧分隔条：GUI 指针拖拽调宽，终端键盘步进与 Home/End 到上下界", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);

  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  const before = app.layout(byId(DOCK_IDS.root("left")));
  expect(before).not.toBeNull();

  // ~keep 实证边界（nsh 0.11.0）：headless 引擎会给可聚焦视图落焦但不投递硬件键（仅输入框接收），键盘步进只在终端目标断言；终端无指针拖拽，拖拽只在 GUI 断言。
  const isTerminal = !app.shows(byId(TOP_TABS_IDS.minimal));
  if (isTerminal) {
    await app.press(byId(DOCK_IDS.resize("left")));
    await app.keyboard.press("Home");
    const narrow = app.layout(byId(DOCK_IDS.root("left")));
    await app.keyboard.press("End");
    const wide = app.layout(byId(DOCK_IDS.root("left")));
    expect(wide!.width).toBeGreaterThan(narrow!.width);
    await app.keyboard.press("ArrowLeft");
    const stepped = app.layout(byId(DOCK_IDS.root("left")));
    expect(stepped!.width).toBeLessThan(wide!.width);
  } else {
    await app.drag(byId(DOCK_IDS.resize("left")), { x: 80 });
    const dragged = app.layout(byId(DOCK_IDS.root("left")));
    expect(dragged).not.toBeNull();
    expect(dragged!.width).toBe(before!.width + 80);
  }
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
