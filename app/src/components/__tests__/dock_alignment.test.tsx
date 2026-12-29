// ~keep
// Dock 单行快切 + 栏内上下分屏回归：三层布局语义经无头状态机单源消费，覆盖胶囊网格分页、分屏/合并、跨栏移动、空间门控与 GUI 拖拽落点。

import { expect, open, test, type App } from "nsh/test";
import { byId, chromeBarHeightPt, icon, LAYOUT } from "../../ui";
import { COMPOSER_IDS } from "../Composer";
import { DOCK_IDS, DOCK_STAGE_IDS } from "../DockContainer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { FOOTER_IDS } from "../Footer";
import { TOP_TABS_IDS } from "../TopTabs";
import { OVERLAY_IDS } from "../overlays/ids";

async function enterConversation(app: App): Promise<void> {
  await app.waitFor(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
}

async function openDockViaPalette(app: App, widgetId: string): Promise<void> {
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock(widgetId)));
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.commandPalette)));
}

function isTerminal(app: App): boolean {
  return !app.shows(byId(TOP_TABS_IDS.minimal));
}

function capsuleText(app: App, edge: "left" | "right", pane: string): string {
  return app.texts(byId(DOCK_IDS.capsule(edge, pane))).join("");
}

test("Dock 单行头部：胶囊显示当前 View 名称与序号/总数，分屏/移动/关闭为带可访问名称的按钮", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));

  const header = app.layout(byId(DOCK_IDS.header("left")));
  expect(header).not.toBeNull();
  expect(header!.height).toBe(chromeBarHeightPt(isTerminal(app)));
  expect(capsuleText(app, "left", "primary")).toContain("Threads");
  expect(capsuleText(app, "left", "primary")).toContain("1/8");
  expect(app.texts(byId(DOCK_IDS.header("left"))).join(" ")).not.toContain("更多(");

  const split = app.accessibility(byId(DOCK_IDS.split("left")));
  expect(split?.role).toBe("button");
  expect(split?.label).toBe("在下方分屏");
  expect(split?.disabled ?? false).toBe(false);
  const move = app.accessibility(byId(DOCK_IDS.move("left")));
  expect(move?.label).toBe("移至右栏");
  const paneClose = app.accessibility(byId(DOCK_IDS.paneClose("left", "primary")));
  expect(paneClose?.label).toBe("关闭分屏：Threads");
  const collapse = app.accessibility(byId(DOCK_IDS.collapse("left")));
  expect(collapse?.label).toBe("收起左栏");
  app.dispose();
});

test("快切胶囊网格：所有视图可按页直接点选，首/尾页翻页按钮禁用，Esc 关闭，快捷键可展开", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));

  await app.press("label:Threads，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", "threads")))).toBe(true);
  expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", "mcp")))).toBe(true);
  expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", "btw")))).toBe(true);
  expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", "files")))).toBe(true);
  expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", "outline")))).toBe(false);
  expect(app.accessibility(byId(DOCK_IDS.gridView("left", "primary", "threads")))?.selected).toBe(true);
  expect(app.accessibility(byId(DOCK_IDS.gridPrev("left", "primary")))?.disabled).toBe(true);
  expect(app.accessibility(byId(DOCK_IDS.gridNext("left", "primary")))?.disabled ?? false).toBe(false);
  expect(app.texts(byId(DOCK_IDS.gridPage("left", "primary"))).join("")).toBe("1/2");

  await app.press("label:下一页");
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.gridPage("left", "primary"))).join("").includes("2/2"),
  );
  for (const id of ["outline", "tasks", "logs", "diffs"]) {
    expect(app.shows(byId(DOCK_IDS.gridView("left", "primary", id)))).toBe(true);
  }
  expect(app.accessibility(byId(DOCK_IDS.gridPrev("left", "primary")))?.disabled ?? false).toBe(false);
  expect(app.accessibility(byId(DOCK_IDS.gridNext("left", "primary")))?.disabled).toBe(true);

  await app.press("label:切换到 Outline");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));
  await app.waitUntil(() => capsuleText(app, "left", "primary").includes("Outline"));
  expect(capsuleText(app, "left", "primary")).toContain("5/8");
  expect(app.shows(byId(DOCK_IDS.outline("left")))).toBe(true);
  // ~keep 选择后焦点回到胶囊触发器：Enter 能重新打开视图网格，Esc 关闭后仍回到触发器。
  await app.keyboard.press("enter");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));
  await app.keyboard.press("enter");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));

  // ~keep 重新展开回到当前视图所在页。
  await app.press("label:Outline，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.gridPage("left", "primary"))).join("").includes("2/2"),
  );
  expect(app.accessibility(byId(DOCK_IDS.gridView("left", "primary", "outline")))?.selected).toBe(true);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));

  // ~keep 快捷键展开当前激活 Dock 的视图网格。
  await app.keyboard.press("alt+v");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));
  app.dispose();
});

test("栏内上下分屏：+分屏拆出下方 View，每个分屏独立 × 关闭，分隔条用 ─ 或 1px 线", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));

  await app.press("label:Threads，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.press("label:在下方分屏：Files");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "primary"))));
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));
  expect(capsuleText(app, "left", "primary")).toContain("Threads");
  expect(capsuleText(app, "left", "split")).toContain("Files");
  expect(capsuleText(app, "left", "split")).toContain("4/8");
  expect(app.shows(byId(DOCK_IDS.files("left")))).toBe(true);
  // ~keep Alt+S 继续追加分屏至最多 3 屏；第三分屏可独立关闭且不影响下方分屏。
  await app.keyboard.press("alt+s");
  await app.waitFor(byId(DOCK_IDS.pane("left", "tertiary")));
  expect(capsuleText(app, "left", "tertiary")).toContain("MCP & Skills");
  await app.press(byId(DOCK_IDS.paneClose("left", "tertiary")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.pane("left", "tertiary"))));
  expect(capsuleText(app, "left", "split")).toContain("Files");

  const divider = app.layout(byId(DOCK_IDS.resizeSplit("left")));
  expect(divider).not.toBeNull();
  expect(app.accessibility(byId(DOCK_IDS.resizeSplit("left")))?.label).toBe("调整上下分屏比例");
  if (isTerminal(app)) {
    expect(app.texts(byId(DOCK_IDS.resizeSplit("left"))).join("")).toContain(icon("rule"));
    expect(divider!.height).toBe(LAYOUT.cellHeightPt);
  } else {
    expect(divider!.height).toBe(LAYOUT.resizeHandleHitPt);
  }

  // ~keep 下栏标题胶囊切换下方 View；下方选单只提供切换动作，不出现第三个分屏。
  await app.press("label:Files，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "split")));
  expect(app.shows(byId(DOCK_IDS.gridSplit("left", "split", "outline")))).toBe(false);
  await app.press("label:下一页");
  await app.waitUntil(() =>
    app.texts(byId(DOCK_IDS.gridPage("left", "split"))).join("").includes("2/2"),
  );
  await app.press("label:切换到 Logs");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("left", "split"))));
  await app.waitUntil(() => capsuleText(app, "left", "split").includes("Logs"));
  expect(capsuleText(app, "left", "split")).toContain("7/8");
  expect(capsuleText(app, "left", "primary")).toContain("Threads");
  expect(app.shows(byId(DOCK_IDS.logs("left")))).toBe(true);

  expect(app.accessibility(byId(DOCK_IDS.paneClose("left", "split")))?.label).toBe(
    "关闭分屏：Logs",
  );
  await app.press(byId(DOCK_IDS.paneClose("left", "split")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.pane("left", "split"))));
  expect(app.shows(byId(DOCK_IDS.resizeSplit("left")))).toBe(false);
  const group = app.layout(byId(DOCK_IDS.paneGroup("left")));
  const top = app.layout(byId(DOCK_IDS.pane("left", "primary")));
  expect(group).not.toBeNull();
  expect(top).not.toBeNull();
  expect(Math.abs(group!.height - top!.height)).toBeLessThanOrEqual(1);

  // ~keep 没有可放的第二 View：右栏仅剩一个 View 时分屏按钮禁用，网格给出空态说明。
  await openDockViaPalette(app, "inspect");
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("活跃卡片"));
  expect(capsuleText(app, "right", "primary")).toContain("1/1");
  expect(app.accessibility(byId(DOCK_IDS.split("right")))?.disabled).toBe(true);
  await app.press("label:活跃卡片，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("right", "primary")));
  expect(
    app.texts(byId(DOCK_IDS.viewMenu("right", "primary"))).some((text) =>
      text.includes("暂无可分屏的其他视图"),
    ),
  ).toBe(true);
  expect(app.accessibility(byId(DOCK_IDS.gridSplit("right", "primary", "surface")))?.disabled).toBe(true);
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("right", "primary"))));
  app.dispose();
});

test("分屏比例与快捷键：GUI 拖拽分隔条、TUI 方向键/Home/End，alt+s/alt+w/alt+n 映射同一指令", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));

  await app.press(byId(DOCK_IDS.split("left")));
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));
  expect(capsuleText(app, "left", "split")).toContain("MCP & Skills");

  const topHeight = (): number => app.layout(byId(DOCK_IDS.pane("left", "primary")))?.height ?? 0;
  const bottomHeight = (): number => app.layout(byId(DOCK_IDS.pane("left", "split")))?.height ?? 0;

  if (isTerminal(app)) {
    await app.press(byId(DOCK_IDS.resizeSplit("left")));
    await app.keyboard.press("Home");
    const small = topHeight();
    expect(small).toBeLessThan(bottomHeight());
    await app.keyboard.press("End");
    const large = topHeight();
    expect(large).toBeGreaterThan(bottomHeight());
    await app.keyboard.press("ArrowUp");
    const steppedDown = topHeight();
    expect(steppedDown).toBeLessThan(large);
    await app.keyboard.press("ArrowDown");
    expect(topHeight()).toBeGreaterThan(steppedDown);
  } else {
    const before = topHeight();
    await app.drag(byId(DOCK_IDS.resizeSplit("left")), { x: 0, y: 48 });
    expect(topHeight()).toBeGreaterThan(before);
    const afterDrag = topHeight();
    await app.drag(byId(DOCK_IDS.resizeSplit("left")), { x: 0, y: -400 });
    expect(topHeight()).toBeLessThan(afterDrag);
  }

  // ~keep alt+w 合并、alt+s 再次分屏、alt+n 切换到下一个视图（与当前下方 View 交换）。
  await app.keyboard.press("alt+w");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.pane("left", "split"))));
  await app.keyboard.press("alt+s");
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));
  expect(capsuleText(app, "left", "split")).toContain("MCP & Skills");
  await app.keyboard.press("alt+n");
  await app.waitUntil(() => capsuleText(app, "left", "primary").includes("MCP & Skills"));
  expect(capsuleText(app, "left", "split")).toContain("Threads");
  await app.keyboard.press("alt+w");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.pane("left", "split"))));
  app.dispose();
});

test("跨栏移动适配分屏：移动当前 View 后源栏自动合并，排空关闭清意图，空栏重开为空态", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  await app.press("label:Threads，打开视图选单");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  await app.press("label:在下方分屏：Files");
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));

  await app.press(byId(DOCK_IDS.move("left")));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("Threads"));
  await app.waitUntil(() => capsuleText(app, "left", "primary").includes("Files"));
  expect(app.shows(byId(DOCK_IDS.pane("left", "split")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);
  expect(app.texts(byId(DOCK_IDS.root("right"))).join(" ")).toContain("nsh 跨端主干");

  // ~keep 右栏依次移走 threads/inspect/surface：最后排空关闭并清除打开意图。
  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("Inspect 摘要"));
  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("活跃卡片"));
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);

  // ~keep 关闭后重开空栏：默认视图已被左栏拥有，保持空组并呈现空态与禁用操作，不崩溃。
  await app.press(isTerminal(app) ? byId(FOOTER_IDS.dockRightToggle) : byId(TOP_TABS_IDS.dockRight));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.waitUntil(() => app.shows(byId(DOCK_IDS.empty("right"))));
  expect(app.texts(byId(DOCK_IDS.empty("right"))).join("")).toContain("此栏暂无视图");
  expect(capsuleText(app, "right", "primary")).toContain("无视图");
  expect(capsuleText(app, "right", "primary")).toContain("0/0");
  expect(app.accessibility(byId(DOCK_IDS.split("right")))?.disabled).toBe(true);
  expect(app.accessibility(byId(DOCK_IDS.move("right")))?.disabled).toBe(true);
  await app.press(byId(DOCK_IDS.collapse("right")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  app.dispose();
});

test("命令面板打开 Dock View 走同一 OPEN_VIEW 指令：接管关闭栏中的视图且不误开源栏", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "inspect");
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(capsuleText(app, "right", "primary")).toContain("Inspect 摘要");

  await app.press(byId(DOCK_IDS.move("right")));
  await app.waitUntil(() => capsuleText(app, "left", "primary").includes("Inspect 摘要"));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("活跃卡片"));
  await app.press(byId(DOCK_IDS.collapse("left")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));

  await openDockViaPalette(app, "inspect");
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("Inspect 摘要"));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);

  // ~keep 当前激活 Dock（右栏）可用快捷键展开视图选单。
  await app.keyboard.press("alt+v");
  await app.waitFor(byId(DOCK_IDS.viewMenu("right", "primary")));
  await app.keyboard.press("escape");
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.viewMenu("right", "primary"))));
  app.dispose();
});

test("整栏收起开关与单分屏 × 语义分离：收起保留布局，关闭末视图才收起该栏", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  await app.press(byId(DOCK_IDS.split("left")));
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));

  expect(app.accessibility(byId(DOCK_IDS.collapse("left")))?.label).toBe("收起左栏");
  await app.press(byId(DOCK_IDS.collapse("left")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("left"))));

  const openLeft = isTerminal(app)
    ? byId(FOOTER_IDS.dockLeftToggle)
    : byId(TOP_TABS_IDS.dockLeft);
  await app.press(openLeft);
  await app.waitFor(byId(DOCK_IDS.root("left")));
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));
  expect(capsuleText(app, "left", "split")).toContain("MCP & Skills");

  await openDockViaPalette(app, "inspect");
  await app.waitFor(byId(DOCK_IDS.root("right")));
  await app.press(byId(DOCK_IDS.paneClose("right", "primary")));
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("活跃卡片"));
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  await app.press(byId(DOCK_IDS.paneClose("right", "primary")));
  await app.waitUntil(() => !app.shows(byId(DOCK_IDS.root("right"))));
  app.dispose();
});

test("三分屏：相邻水平分隔条可拖拽/步进调比，关闭中间分屏后剩余分屏重排归一", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  await app.press(byId(DOCK_IDS.split("left")));
  await app.waitFor(byId(DOCK_IDS.pane("left", "split")));
  await app.press(byId(DOCK_IDS.split("left")));
  await app.waitFor(byId(DOCK_IDS.pane("left", "tertiary")));
  expect(capsuleText(app, "left", "primary")).toContain("Threads");
  expect(capsuleText(app, "left", "split")).toContain("MCP & Skills");
  expect(capsuleText(app, "left", "tertiary")).toContain("btw");
  expect(app.shows(byId(DOCK_IDS.resizeSplit("left")))).toBe(true);
  expect(app.shows(byId(DOCK_IDS.resizeSplit("left", 1)))).toBe(true);
  expect(app.accessibility(byId(DOCK_IDS.resizeSplit("left", 1)))?.label).toBe(
    "调整第二个分屏比例",
  );
  expect(app.accessibility(byId(DOCK_IDS.split("left")))?.disabled).toBe(true);

  const middleHeight = (): number =>
    app.layout(byId(DOCK_IDS.pane("left", "split")))?.height ?? 0;
  if (isTerminal(app)) {
    const before = middleHeight();
    await app.press(byId(DOCK_IDS.resizeSplit("left", 1)));
    await app.keyboard.press("Home");
    expect(middleHeight()).toBeLessThan(before);
  } else {
    const before = middleHeight();
    await app.drag(byId(DOCK_IDS.resizeSplit("left", 1)), { x: 0, y: 48 });
    expect(middleHeight()).toBeGreaterThan(before);
  }

  await app.press(byId(DOCK_IDS.paneClose("left", "split")));
  await app.waitUntil(() => capsuleText(app, "left", "split").includes("btw"));
  expect(app.shows(byId(DOCK_IDS.pane("left", "tertiary")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.resizeSplit("left", 1)))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.resizeSplit("left")))).toBe(true);
  expect(capsuleText(app, "left", "primary")).toContain("Threads");
  app.dispose();
});

test("b4：MCP & Skills 树受控选中，点击 Skills 高亮落在 skills 不回弹 MCP", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  await openDockViaPalette(app, "mcp");
  await app.waitFor(byId(DOCK_IDS.mcp("left")));
  await app.waitFor("role:treeitem[Skills]");
  await app.press("role:treeitem[Skills]");
  await app.waitUntil(
    () => app.accessibility("role:treeitem[Skills]")?.selected === true,
  );
  expect(app.accessibility("role:treeitem[Skills]")?.selected).toBe(true);
  expect(app.accessibility("role:treeitem[MCP]")?.selected ?? false).toBe(false);
  app.dispose();
});

test("GUI 拖拽落点：胶囊拖入目标栏上半区拆分为上下分屏并显示虚线提示，拖入主舞台右缘自动开栏停靠", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  if (isTerminal(app)) {
    // ~keep TUI 无指针拖拽；落点契约与统一指令由 dockLayout 单测与跨栏/分屏交互用例覆盖。
    app.dispose();
    return;
  }
  await openDockViaPalette(app, "threads");
  await app.waitFor(byId(DOCK_IDS.root("left")));
  await openDockViaPalette(app, "inspect");
  await app.waitFor(byId(DOCK_IDS.root("right")));

  const source = app.layout(byId(DOCK_IDS.capsule("left", "primary")));
  const right = app.layout(byId(DOCK_IDS.root("right")));
  expect(source).not.toBeNull();
  expect(right).not.toBeNull();
  const targetX = right!.x + right!.width / 2;
  const targetY = right!.y + 24 + (right!.height - 24) * 0.25;
  const dx = targetX - (source!.x + source!.width / 2);
  const dy = targetY - (source!.y + source!.height / 2);
  // ~keep headless 默认是手机触摸指针：dragValue 源需长按越过 long-press 阈值；桌面 GUI 鼠标移动超过 4pt 即进入同一拖拽/落点内核。
  await app.dragAndHold(byId(DOCK_IDS.capsule("left", "primary")), { x: dx, y: dy }, { hold: 800 });
  await app.waitUntil(() => app.shows(byId(DOCK_IDS.dropHint("right"))));
  await app.drop();
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("Threads"));
  await app.waitFor(byId(DOCK_IDS.pane("right", "split")));
  expect(capsuleText(app, "right", "split")).toContain("Inspect 摘要");
  expect(app.shows(byId(DOCK_IDS.dropHint("right")))).toBe(false);
  await app.waitUntil(() => capsuleText(app, "left", "primary").includes("MCP & Skills"));

  // ~keep 拖入主舞台右缘：自动打开右栏并停靠到顶部（已打开则插入首位并设为当前视图）。
  const source2 = app.layout(byId(DOCK_IDS.capsule("left", "primary")));
  const stage = app.layout(byId(DOCK_STAGE_IDS.root));
  expect(source2).not.toBeNull();
  expect(stage).not.toBeNull();
  const stageX = stage!.x + stage!.width - 8;
  const stageY = stage!.y + stage!.height / 2;
  await app.dragAndHold(byId(DOCK_IDS.capsule("left", "primary")), {
    x: stageX - (source2!.x + source2!.width / 2),
    y: stageY - (source2!.y + source2!.height / 2),
  }, { hold: 800 });
  await app.waitUntil(() => app.shows(byId(DOCK_STAGE_IDS.hint("stageRight"))));
  await app.drop();
  await app.waitUntil(() => capsuleText(app, "right", "primary").includes("MCP & Skills"));
  expect(app.shows(byId(DOCK_STAGE_IDS.hint("stageRight")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(true);
  app.dispose();
});
