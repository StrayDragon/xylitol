// ~keep
// 多视口 cells 回归：三档视口 × Light/Dark 采样真实 TUI 细胞，并覆盖 Toast、Dock、DiffView、心跳/CAS、Esc、PUA 与 Web 截图入口。

import { expect, open, test, type App } from "nsh/test";
import { APP_IDS } from "../App";
import { byId, icon, LAYOUT, TREE_IDS, type IconName } from "../ui";
import { FOOTER_IDS } from "../components/Footer";
import { COMPOSER_IDS } from "../components/Composer";
import { DOCK_IDS } from "../components/DockContainer";
import { TOP_TABS_IDS } from "../components/TopTabs";
import { TOAST_IDS } from "../ui/ToastOverlay";
import { STREAM_IDS } from "../components/stream/ids";
import { EMPTY_STATE_IDS } from "../components/EmptyState";
import { OVERLAY_IDS } from "../components/overlays/ids";
import { INLINE_BANNER_IDS } from "../components/InlineBanner";
import { DECISION_CARD_IDS } from "../components/DecisionCard";
import { SURFACE_CARD_IDS } from "../components/SurfaceCard";
import { createAppStore } from "../store";
import { MemoryMockTransport } from "../transport";

const SCENARIO_STORAGE_KEY = "xylitol.test.viewport-scenario";

const CORE_PUA_ICONS: readonly IconName[] = Object.freeze([
  "brand",
  "check",
  "error",
  "running",
  "file",
  "skill",
  "branch",
  "alert",
  "mcp",
  "prompt",
]);

type Theme = "light" | "dark";

interface Cell {
  symbol: string;
  fg: string;
  bg: string;
  underline: string;
  modifiers: string[];
}

interface Picture {
  format: string;
  version: number;
  width: number;
  height: number;
  rows: Cell[][];
}

interface ViewportCase {
  cols: number;
  width: number;
  height: number;
}

interface Frame {
  x: number;
  y: number;
  width: number;
  height: number;
  hidden: boolean;
  clipped: boolean;
}

const VIEWPORTS: readonly ViewportCase[] = Object.freeze([
  { cols: 80, width: 640, height: 384 },
  { cols: 100, width: 800, height: 480 },
  { cols: 120, width: 960, height: 544 },
]);

const THEMES: readonly Theme[] = Object.freeze(["light", "dark"]);

const EMOJI_RE = /[\p{Emoji_Presentation}\uFE0F\u23E9-\u23FA]/u;
const NESTED_BORDER_CHARS = "┌┐└┘├┤┬┴┼╭╮╰╯╔╗╚╝╠╣╦╩╬";

async function openScenario(
  scenario: string,
  viewport: ViewportCase,
  theme: Theme,
  waitShell: boolean = true,
): Promise<App> {
  const app = await open("./ViewportCellsFixture.tsx", {
    width: viewport.width,
    height: viewport.height,
    colorScheme: theme,
    storage: { [SCENARIO_STORAGE_KEY]: scenario },
  });
  if (waitShell) await app.waitFor(byId(APP_IDS.shell));
  return app;
}

async function captureCells(app: App, label: string): Promise<Picture | null> {
  let bytes: Uint8Array;
  try {
    bytes = await app.screenshot(`.nsh/${label}.cells.json`);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (message.includes("screenshot needs a real platform")) return null;
    throw error;
  }
  return JSON.parse(new TextDecoder().decode(bytes)) as Picture;
}

function rowText(picture: Picture, y: number): string {
  return picture.rows[y].map((cell) => cell.symbol).join("");
}

function compact(value: string): string {
  return value.replace(/\s+/g, "");
}

function allText(picture: Picture): string {
  return picture.rows.map((_, y) => rowText(picture, y)).join("\n");
}

function findCompactRow(picture: Picture, needle: string): number | null {
  const target = compact(needle);
  for (let y = 0; y < picture.height; y += 1) {
    if (compact(rowText(picture, y)).includes(target)) return y;
  }
  return null;
}

function findText(picture: Picture, needle: string): { x: number; y: number } | null {
  for (let y = 0; y < picture.height; y += 1) {
    const x = rowText(picture, y).indexOf(needle);
    if (x >= 0) return { x, y };
  }
  return null;
}

function stripeAt(picture: Picture, x: number, y: number): boolean {
  const symbol = picture.rows[y]?.[x]?.symbol ?? "";
  return symbol === "▎" || symbol === "│";
}

function assertNoReversedDim(picture: Picture): void {
  for (const row of picture.rows) {
    for (const cell of row) {
      if (cell.modifiers.includes("reversed")) {
        expect(cell.modifiers.includes("dim")).toBe(false);
      }
    }
  }
}

function assertToastFrameInside(picture: Picture, viewport: ViewportCase): void {
  const messageY = findCompactRow(picture, "已复制 export 提示");
  expect(messageY).not.toBeNull();
  const right = viewport.cols - 1;
  expect(picture.rows[messageY! - 1][right].symbol).toBe("╮");
  expect(picture.rows[messageY!][right].symbol).toBe("│");
  expect(picture.rows[messageY! + 1][right].symbol).toBe("╯");
}

function assertPictureShape(picture: Picture, viewport: ViewportCase): void {
  expect(picture.format).toBe("nsh-tui-cells");
  expect(picture.version).toBe(1);
  expect(picture.width).toBe(viewport.cols);
  expect(picture.height).toBe(viewport.height / 16);
  expect(picture.rows.length).toBe(picture.height);
  for (const row of picture.rows) {
    expect(row.length).toBe(picture.width);
    for (const cell of row) {
      expect(cell.symbol.length > 0).toBe(true);
      expect(typeof cell.fg).toBe("string");
      expect(typeof cell.bg).toBe("string");
    }
  }
}

function assertNoEmoji(picture: Picture): void {
  for (const row of picture.rows) {
    for (const cell of row) {
      expect(EMOJI_RE.test(cell.symbol)).toBe(false);
    }
  }
}

function assertNoNestedBorders(picture: Picture): void {
  const text = allText(picture);
  for (const char of NESTED_BORDER_CHARS) {
    expect(text.includes(char)).toBe(false);
  }
}

function rectsOverlap(a: Frame, b: Frame): boolean {
  return (
    a.x < b.x + b.width &&
    a.x + a.width > b.x &&
    a.y < b.y + b.height &&
    a.y + a.height > b.y
  );
}

function assertMainRegions(app: App, viewport: ViewportCase): void {
  const shell = app.layout(byId(APP_IDS.shell));
  expect(shell).not.toBeNull();
  expect(shell!.width).toBe(viewport.width);
  expect(shell!.height).toBe(viewport.height);
  expect(shell!.clipped).toBe(false);

  const footer = app.layout(byId(FOOTER_IDS.root));
  expect(footer).not.toBeNull();
  expect(footer!.height).toBe(16);
  expect(footer!.clipped).toBe(false);
  expect(footer!.y + footer!.height).toBeLessThanOrEqual(viewport.height);

  const composer = app.layout(byId(COMPOSER_IDS.root));
  if (composer) {
    expect(composer.y + composer.height).toBeLessThanOrEqual(viewport.height);
    expect(composer.clipped).toBe(false);
    expect(rectsOverlap(composer, footer!)).toBe(false);
  }

  const tabs = app.layout(byId(TOP_TABS_IDS.root));
  if (tabs) {
    expect(tabs.height).toBe(16);
    expect(tabs.y).toBe(0);
    expect(tabs.clipped).toBe(false);
    expect(rectsOverlap(tabs, footer!)).toBe(false);
  }
}

function assertFooterBasics(app: App): void {
  const footerText = compact(app.texts(byId(FOOTER_IDS.root)).join(""));
  expect(footerText).toContain("cache65%");
  expect(app.shows(byId(FOOTER_IDS.statusIcon))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.status))).toBe(true);
  expect(app.shows(byId(FOOTER_IDS.cache))).toBe(true);
}

class HangingTransport extends MemoryMockTransport {
  async submitInput(): Promise<void> {}
}

test(
  "三档视口双主题 cells：S1/S2/S3 顶栏、Dock、DiffView、Footer 与无边框布局",
  async () => {
    const pictures = new Map<string, Picture>();

    for (const viewport of VIEWPORTS) {
      for (const theme of THEMES) {
        const start = await openScenario("start", viewport, theme);
        const startPic = await captureCells(start, `start-${viewport.cols}-${theme}`);
        if (!startPic) {
          start.dispose();
          return;
        }
        assertPictureShape(startPic, viewport);
        expect(start.shows(byId(EMPTY_STATE_IDS.root))).toBe(true);
        expect(start.shows(byId(TOP_TABS_IDS.root))).toBe(false);
        expect(start.layout(byId(TOP_TABS_IDS.root))).toBeNull();
        const startText = compact(allText(startPic));
        expect(startText).toContain("xylitol");
        expect(startText).not.toContain("轨迹与变更");
        assertFooterBasics(start);
        assertMainRegions(start, viewport);
        assertNoEmoji(startPic);
        assertNoNestedBorders(startPic);
        pictures.set(`start-${viewport.cols}-${theme}`, startPic);
        start.dispose();

        const convo = await openScenario("conversation-docks", viewport, theme);
        const convoPic = await captureCells(
          convo,
          `conversation-docks-${viewport.cols}-${theme}`,
        );
        if (!convoPic) {
          convo.dispose();
          return;
        }
        assertPictureShape(convoPic, viewport);
        expect(convo.shows(byId(TOP_TABS_IDS.root))).toBe(false);
        expect(convo.layout(byId(TOP_TABS_IDS.root))).toBeNull();
        const convoText = compact(allText(convoPic));
        expect(convoText).not.toContain("轨迹与变更");

        const leftOpen = convo.shows(byId(DOCK_IDS.root("left")));
        const rightOpen = convo.shows(byId(DOCK_IDS.root("right")));
        if (viewport.cols === 80) {
          expect(leftOpen).toBe(false);
          expect(rightOpen).toBe(false);
        } else {
          expect(leftOpen).toBe(true);
          expect(rightOpen).toBe(true);
        }

        const composer = convo.layout(byId(COMPOSER_IDS.root));
        expect(composer).not.toBeNull();
        expect(composer!.clipped).toBe(false);
        const composerLeft = Math.floor(composer!.x / LAYOUT.cellWidthPt);
        const composerRight = Math.ceil(
          (composer!.x + composer!.width) / LAYOUT.cellWidthPt,
        );
        const composerInputY = findCompactRow(convoPic, "继续输入");
        const composerHintY = findCompactRow(convoPic, "Enter发送");
        expect(composerInputY).not.toBeNull();
        expect(composerHintY).not.toBeNull();
        expect(composerHintY!).toBeGreaterThanOrEqual(composerInputY!);
        const stripeColumns: number[] = [];
        for (let x = composerLeft; x < composerRight; x += 1) {
          if (stripeAt(convoPic, x, composerInputY!)) stripeColumns.push(x);
        }
        expect(stripeColumns.length).toBeGreaterThan(0);
        const composerStripe = stripeColumns[stripeColumns.length - 1];
        for (let y = composerInputY!; y <= composerHintY!; y += 1) {
          expect(stripeAt(convoPic, composerStripe, y)).toBe(true);
        }
        if (viewport.cols === 80) {
          const narrowText = compact(allText(convoPic));
          expect(narrowText).not.toContain("Ctrl+B");
          expect(narrowText).not.toContain("Ctrl+\\");
        }
        if (viewport.cols === 120) {
          const hintRow = compact(rowText(convoPic, composerHintY!));
          expect(hintRow).toContain("Enter发送");
          expect(hintRow).toContain("排队");
          expect(hintRow).toContain("换行");
          expect(hintRow).toContain("Enter发送·Alt+Enter排队·Ctrl+J换行");
          expect(hintRow).not.toContain("取消");
          const headerRow = compact(rowText(convoPic, 0));
          expect(headerRow).toContain("Threads1/8");
          expect(headerRow).toContain("Inspect摘要");
          expect(allText(convoPic)).toContain("│");
        }
        assertNoReversedDim(convoPic);

        if (viewport.cols === 120) {
          const left = convo.layout(byId(DOCK_IDS.root("left")));
          const right = convo.layout(byId(DOCK_IDS.root("right")));
          expect(left).not.toBeNull();
          expect(right).not.toBeNull();
          expect(left!.x).toBe(0);
          expect(left!.width).toBe(224);
          expect(left!.width).toBe(28 * 8);
          expect(right!.x + right!.width).toBe(viewport.width);
          expect(right!.width).toBe(28 * 8);
          expect(composer!.x).toBe(left!.width);
          expect(composer!.x + composer!.width).toBe(right!.x);
          expect(composer!.width).toBe(512);
          const leftDividerX = Math.floor(left!.width / LAYOUT.cellWidthPt) - 1;
          const rightDividerX = Math.floor(right!.x / LAYOUT.cellWidthPt);
          for (const dividerX of [leftDividerX, rightDividerX]) {
            const colSymbols = convoPic.rows.slice(0, -1).map((row) => row[dividerX]?.symbol);
            expect(colSymbols.some((sym) => sym === "│")).toBe(true);
            expect(colSymbols).not.toContain("…");
          }
        }

        const oldPos = findText(convoPic, "let width = 80;");
        const newPos = findText(convoPic, "let width = 120;");
        expect(oldPos).not.toBeNull();
        expect(newPos).not.toBeNull();
        // ~keep 双 Dock 占去 56 列后主栏仅 64 列，按扣除 Dock 后的可用宽度落 unified 单行渲染。
        expect(newPos!.y).not.toBe(oldPos!.y);

        assertFooterBasics(convo);
        expect(convo.count(byId(STREAM_IDS.taskHeartbeat))).toBe(1);
        expect(convo.texts(byId(STREAM_IDS.taskHeartbeat)).join("")).toContain("tool · 2.5s");
        expect(convo.shows(byId(STREAM_IDS.assistantRow("stream:live")))).toBe(true);
        expect(convo.shows(byId(STREAM_IDS.execCas("tool:tc_big_cas")))).toBe(false);
        expect(convoText).not.toContain("CAS·已载");

        assertMainRegions(convo, viewport);
        assertNoEmoji(convoPic);
        assertNoNestedBorders(convoPic);
        pictures.set(`conversation-docks-${viewport.cols}-${theme}`, convoPic);

        await convo.press(byId(STREAM_IDS.execTrigger("tool:tc_big_cas")));
        expect(convo.shows(byId(STREAM_IDS.execCas("tool:tc_big_cas")))).toBe(true);
        expect(convo.texts(byId(STREAM_IDS.execCas("tool:tc_big_cas"))).join("")).toContain(
          "CAS · 已载",
        );
        await convo.press(byId(STREAM_IDS.execTrigger("tool:tc_big_cas")));
        expect(convo.shows(byId(STREAM_IDS.execCas("tool:tc_big_cas")))).toBe(false);
        convo.dispose();

        const inspect = await openScenario("inspect", viewport, theme);
        const inspectPic = await captureCells(inspect, `inspect-${viewport.cols}-${theme}`);
        if (!inspectPic) {
          inspect.dispose();
          return;
        }
        assertPictureShape(inspectPic, viewport);
        expect(inspect.count(byId(TOP_TABS_IDS.root))).toBe(1);
        expect(inspect.shows(byId(TOP_TABS_IDS.root))).toBe(true);
        expect(compact(rowText(inspectPic, 0))).toContain("Inspect");
        expect(compact(rowText(inspectPic, 0))).toContain("轨迹与变更");
        if (viewport.cols === 80) {
          const oldDiffY = findCompactRow(inspectPic, '"command"');
          const newDiffY = findCompactRow(inspectPic, "bigoutput");
          expect(oldDiffY).not.toBeNull();
          expect(newDiffY).not.toBeNull();
          expect(newDiffY).not.toBe(oldDiffY);
        }
        assertFooterBasics(inspect);
        assertMainRegions(inspect, viewport);
        assertNoEmoji(inspectPic);
        pictures.set(`inspect-${viewport.cols}-${theme}`, inspectPic);
        inspect.dispose();
      }
    }

    for (const viewport of VIEWPORTS) {
      const light = pictures.get(`start-${viewport.cols}-light`);
      const dark = pictures.get(`start-${viewport.cols}-dark`);
      expect(Boolean(light && dark)).toBe(true);
      const palette = (picture: Picture) =>
        Array.from(
          new Set(picture.rows.flat().flatMap((cell) => [cell.bg, cell.fg])),
        ).sort();
      expect(palette(light!)).not.toEqual(palette(dark!));
      const foregrounds = (picture: Picture) =>
        Array.from(new Set(picture.rows.flat().map((cell) => cell.fg))).sort();
      expect(foregrounds(light!)).not.toEqual(foregrounds(dark!));
    }
  },
  180_000,
);

test(
  "TUI 本地来源不出现外部注入标签，真正外部来源仍保留轻标",
  async () => {
    for (const theme of THEMES) {
      const app = await openScenario("conversation-local-tui", VIEWPORTS[0], theme);
      const pic = await captureCells(app, `conversation-local-tui-80-${theme}`);
      if (!pic) {
        app.dispose();
        return;
      }
      assertPictureShape(pic, VIEWPORTS[0]);
      const text = compact(allText(pic));
      expect(text).toContain("本地TUI发言");
      expect(text).toContain("外部来源发言");
      expect(text).toContain("acp·外部注入");
      const localY = findCompactRow(pic, "本地TUI发言");
      expect(localY).not.toBeNull();
      expect(compact(rowText(pic, localY!))).not.toContain("外部注入");
      expect(text).not.toContain("tui·外部注入");
      assertNoEmoji(pic);
      app.dispose();
    }
  },
  180_000,
);

test(
  "ToastOverlay：右上角非聚焦、不挡底栏输入、顶栏展开下移一行且单例挂载",
  async () => {
    for (const viewport of VIEWPORTS) {
      for (const theme of THEMES) {
        const convo = await openScenario("conversation-toast", viewport, theme);
        const convoPic = await captureCells(
          convo,
          `conversation-toast-${viewport.cols}-${theme}`,
        );
        if (!convoPic) {
          convo.dispose();
          return;
        }
        assertPictureShape(convoPic, viewport);
        expect(convo.count(byId(TOAST_IDS.overlay))).toBe(1);
        expect(convo.count(byId(TOAST_IDS.item("toast_1")))).toBe(1);
        expect(convo.texts(byId(TOAST_IDS.message)).join("")).toContain(
          "已复制 export 提示",
        );
        expect(convo.layout(byId(TOAST_IDS.stack))).toBeNull();
        const convoToastY = findCompactRow(convoPic, "已复制 export 提示");
        expect(convoToastY).not.toBeNull();
        expect(convoToastY!).toBeGreaterThan(0);
        expect(convoToastY!).toBeLessThan(viewport.height / 16 - 1);
        const convoToast = convo.layout(byId(TOAST_IDS.item("toast_1")));
        const composer = convo.layout(byId(COMPOSER_IDS.root));
        const footer = convo.layout(byId(FOOTER_IDS.root));
        expect(convoToast).not.toBeNull();
        expect(composer).not.toBeNull();
        expect(footer).not.toBeNull();
        assertToastFrameInside(convoPic, viewport);
        expect(rectsOverlap(convoToast!, composer!)).toBe(false);
        expect(rectsOverlap(convoToast!, footer!)).toBe(false);
        expect(convoToast!.y + convoToast!.height).toBeLessThanOrEqual(composer!.y);
        assertNoEmoji(convoPic);

        await convo.type(byId(COMPOSER_IDS.input), "仍可输入");
        expect(convo.value(byId(COMPOSER_IDS.input))).toBe("仍可输入");
        const convoToastFrameY = convoToast!.y;
        convo.dispose();

        const inspect = await openScenario("inspect-toast", viewport, theme);
        const inspectPic = await captureCells(
          inspect,
          `inspect-toast-${viewport.cols}-${theme}`,
        );
        if (!inspectPic) {
          inspect.dispose();
          return;
        }
        assertPictureShape(inspectPic, viewport);
        expect(inspect.count(byId(TOAST_IDS.overlay))).toBe(1);
        expect(inspect.count(byId(TOAST_IDS.item("toast_1")))).toBe(1);
        expect(inspect.count(byId(TOP_TABS_IDS.root))).toBe(1);
        expect(compact(rowText(inspectPic, 0))).toContain("Inspect");
        expect(compact(rowText(inspectPic, 0))).toContain("轨迹与变更");
        const inspectToastY = findCompactRow(inspectPic, "已复制 export 提示");
        expect(inspectToastY).toBe(convoToastY! + 1);
        const inspectToast = inspect.layout(byId(TOAST_IDS.item("toast_1")));
        const tabs = inspect.layout(byId(TOP_TABS_IDS.root));
        expect(inspectToast).not.toBeNull();
        expect(tabs).not.toBeNull();
        assertToastFrameInside(inspectPic, viewport);
        expect(inspectToast!.y).toBe(convoToastFrameY + 16);
        expect(inspectToast!.y + inspectToast!.height).toBeGreaterThan(tabs!.height);
        assertFooterBasics(inspect);
        assertNoEmoji(inspectPic);
        inspect.dispose();
      }
    }
  },
  180_000,
);

test(
  "80 列 Footer 保留状态/警示与 cache%，重连/断连图标语义一致",
  async () => {
    const cases: ReadonlyArray<{ scenario: string; label: string; iconName: IconName }> = [
      { scenario: "conversation-reconnect", label: "重连中", iconName: "running" },
      { scenario: "conversation-disconnect", label: "已断连", iconName: "error" },
    ];
    for (const theme of THEMES) {
      for (const item of cases) {
        const app = await openScenario(item.scenario, VIEWPORTS[0], theme);
        const pic = await captureCells(app, `${item.scenario}-80-${theme}`);
        if (!pic) {
          app.dispose();
          return;
        }
        assertPictureShape(pic, VIEWPORTS[0]);
        expect(app.shows(byId(FOOTER_IDS.alert))).toBe(true);
        expect(app.texts(byId(FOOTER_IDS.alert)).join("")).toContain(item.label);
        expect(app.texts(byId(FOOTER_IDS.statusIcon)).join("")).toBe(
          icon(item.iconName, "nerd"),
        );
        expect(app.texts(byId(FOOTER_IDS.cache)).join("")).toContain("cache 65%");
        const rowY = findCompactRow(pic, item.label);
        expect(rowY).not.toBeNull();
        expect(rowText(pic, rowY!)).toContain(icon(item.iconName, "nerd"));
        expect(compact(rowText(pic, rowY!))).toContain("cache65%");
        expect(app.shows(byId(INLINE_BANNER_IDS.root))).toBe(false);
        expect(app.shows(byId(TOAST_IDS.noticeZone))).toBe(true);
        expect(compact(app.texts(byId(TOAST_IDS.noticeZone)).join(""))).toContain(
          "持久异常1条",
        );
        expect(app.shows(byId(TOAST_IDS.notice("host_disconnected")))).toBe(true);
        const notice = app.layout(byId(TOAST_IDS.notice("host_disconnected")));
        const noticeComposer = app.layout(byId(COMPOSER_IDS.root));
        const noticeFooter = app.layout(byId(FOOTER_IDS.root));
        expect(notice).not.toBeNull();
        expect(noticeComposer).not.toBeNull();
        expect(noticeFooter).not.toBeNull();
        expect(rectsOverlap(notice!, noticeComposer!)).toBe(false);
        expect(rectsOverlap(notice!, noticeFooter!)).toBe(false);
        assertMainRegions(app, VIEWPORTS[0]);
        assertNoEmoji(pic);
        app.dispose();
      }
    }
  },
  180_000,
);

test(
  "10 个核心 Nerd Font PUA 码位占 1 Cell 且全屏零 Emoji",
  async () => {
    for (const theme of THEMES) {
      const app = await open("./ViewportCellsFixture.tsx", {
        width: VIEWPORTS[0].width,
        height: VIEWPORTS[0].height,
        colorScheme: theme,
        storage: { [SCENARIO_STORAGE_KEY]: "icons" },
      });
      await app.waitFor("A");
      const pic = await captureCells(app, `icons-80-${theme}`);
      if (!pic) {
        app.dispose();
        return;
      }
      assertPictureShape(pic, VIEWPORTS[0]);
      const expected = CORE_PUA_ICONS.map((name) => `A${icon(name, "nerd")}B`).join("");
      expect(rowText(pic, 0).trimEnd()).toBe(expected);
      for (const name of CORE_PUA_ICONS) {
        const glyph = icon(name, "nerd");
        expect([...glyph].length).toBe(1);
        expect(EMOJI_RE.test(glyph)).toBe(false);
      }
      assertNoEmoji(pic);
      app.dispose();
    }
  },
  180_000,
);

test("模态弹层键位隔离、单例 Dialog/Overlay 与补全外 Tab 不被吞键", async () => {
  const app = await openScenario("conversation", VIEWPORTS[1], "light");
  await app.type(byId(COMPOSER_IDS.input), "草稿内容");
  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModal));
  expect(app.count(byId(OVERLAY_IDS.editorModal))).toBe(1);
  expect(app.count(byId(COMPOSER_IDS.root))).toBe(1);

  await app.keyboard.press("alt+enter");
  expect(app.shows(byId(COMPOSER_IDS.followupQueue))).toBe(false);
  expect(app.count(byId(OVERLAY_IDS.editorModal))).toBe(1);

  await app.keyboard.press("tab");
  expect(app.shows(byId(COMPOSER_IDS.completion))).toBe(false);

  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.editorModal))).toBe(false);
  const draftAfterModal = app.value(byId(COMPOSER_IDS.input));
  expect(draftAfterModal).toContain("草稿内容");
  expect(app.shows(byId(COMPOSER_IDS.completion))).toBe(false);

  await app.keyboard.press("tab");
  await app.keyboard.press("tab");
  expect(app.shows(byId(COMPOSER_IDS.completion))).toBe(false);
  expect(app.value(byId(COMPOSER_IDS.input))).toBe(draftAfterModal);

  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  expect(app.count(byId(OVERLAY_IDS.commandPalette))).toBe(1);
  expect(app.count(byId(TOAST_IDS.overlay))).toBe(0);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);

  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteCommand("theme")));
  await app.waitFor(byId(TOAST_IDS.overlay));
  expect(app.count(byId(TOAST_IDS.overlay))).toBe(1);
  expect(app.count(byId(TOAST_IDS.item("toast_1")))).toBe(1);
  expect(app.count(byId(OVERLAY_IDS.commandPalette))).toBe(0);

  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  expect(app.count(byId(TOAST_IDS.overlay))).toBe(1);
  expect(app.count(byId(OVERLAY_IDS.commandPalette))).toBe(1);
  await app.keyboard.press("escape");
  app.dispose();
});

test("Esc 分级同步：Overlay/灯箱 > Running > S3_Inspect，Toast 持续可见且草稿保留", async () => {
  const store = createAppStore(new HangingTransport());
  await store.bootstrap();
  store.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" });
  store.setComposerDraft("保留草稿");
  store.openLightbox("lb_1", "data:image/png;base64,iVBORw0KGgo=", "预览");
  store.pushToast("提示", "info", 0);
  store.submit("后台任务");

  expect(store.nav().screen).toBe("S3_Inspect");
  expect(store.nav().overlay).toBe("imageLightbox");
  expect(store.nav().context.isRunning).toBe(true);
  expect(store.nav().toast).toBe("visible");
  expect(store.composerDraft()).toBe("保留草稿");

  store.dispatchNav({ type: "ESC" });
  expect(store.nav().overlay).toBe("none");
  expect(store.lightbox()).toBeNull();
  expect(store.composerDraft()).toBe("保留草稿");
  expect(store.nav().context.isRunning).toBe(true);
  expect(store.nav().screen).toBe("S3_Inspect");
  expect(store.nav().toast).toBe("visible");

  store.dispatchNav({ type: "ESC" });
  expect(store.composerDraft()).toBe("保留草稿");
  expect(store.nav().context.isRunning).toBe(false);
  expect(store.nav().screen).toBe("S3_Inspect");
  expect(store.nav().toast).toBe("visible");

  store.dispatchNav({ type: "ESC" });
  expect(store.nav().screen).toBe("S1_Start");
  expect(store.composerDraft()).toBe("保留草稿");
  expect(store.nav().toast).toBe("visible");

  store.dispatchNav({ type: "ESC" });
  expect(store.nav().toast).toBe("visible");
  expect(store.toasts().length).toBe(1);
  store.dispose();
});

test("Web ToastOverlay 走 Overlay + 显式宽度 ToastStack", async () => {
  const app = await openScenario(
    "conversation-toast",
    { cols: 160, width: 1280, height: 800 },
    "light",
  );
  if (!app.shows(byId(TOAST_IDS.stack))) {
    app.dispose();
    return;
  }
  expect(app.count(byId(TOAST_IDS.overlay))).toBe(1);
  expect(app.count(byId(TOAST_IDS.stack))).toBe(1);
  expect(app.count(byId(TOAST_IDS.item("toast_1")))).toBe(1);
  expect(app.texts(byId(TOAST_IDS.message)).join("")).toContain("已复制 export 提示");
  const stack = app.layout(byId(TOAST_IDS.stack));
  expect(stack).not.toBeNull();
  expect(stack!.width).toBe(288);
  app.dispose();
});

test("Web 实机截图采样", async () => {
  const cases: ReadonlyArray<{ scenario: string; label: string; theme: Theme }> = [
    { scenario: "start", label: "web-start-light", theme: "light" },
    { scenario: "start", label: "web-start-dark", theme: "dark" },
    { scenario: "conversation-docks", label: "web-conversation-light", theme: "light" },
    { scenario: "conversation-docks", label: "web-conversation-dark", theme: "dark" },
    { scenario: "inspect", label: "web-inspect-light", theme: "light" },
    { scenario: "inspect", label: "web-inspect-dark", theme: "dark" },
  ];
  for (const item of cases) {
    const app = await openScenario(
      item.scenario,
      { cols: 160, width: 1280, height: 800 },
      item.theme,
    );
    let bytes: Uint8Array;
    try {
      bytes = await app.screenshot();
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (message.includes("screenshot needs a real platform")) {
        app.dispose();
        return;
      }
      throw error;
    }
    const isPng =
      bytes.length > 8 &&
      bytes[0] === 0x89 &&
      bytes[1] === 0x50 &&
      bytes[2] === 0x4e &&
      bytes[3] === 0x47;
    if (!isPng) {
      app.dispose();
      return;
    }
    await app.screenshot(`.nsh/${item.label}.png`);
    app.dispose();
  }
}, 180_000);
test("Web TreeView 默认渲染提供层级缩进与折叠箭头", async () => {
  const app = await openScenario("tree", VIEWPORTS[2], "light", false);
  if (!app.shows(byId(TREE_IDS.item("root")))) {
    app.dispose();
    return;
  }
  await app.waitFor(byId(TREE_IDS.item("root")));
  const parent = app.layout(byId(TREE_IDS.item("root")));
  const child = app.layout(byId(TREE_IDS.item("child")));
  expect(parent).not.toBeNull();
  expect(child).not.toBeNull();
  expect(child!.x).toBeGreaterThan(parent!.x);
  expect(app.shows(byId(TREE_IDS.icon("root")))).toBe(true);
  app.dispose();
});

test("TUI 选中与聚焦态不出现 reversed+dim 对比度缺陷", async () => {
  for (const theme of THEMES) {
    const app = await openScenario("conversation-docks", VIEWPORTS[2], theme);
    const pic = await captureCells(app, `conversation-docks-120-${theme}`);
    if (!pic) {
      app.dispose();
      return;
    }
    assertNoReversedDim(pic);
    let reversedCount = 0;
    for (const row of pic.rows) {
      for (const cell of row) {
        if (cell.modifiers.includes("reversed")) reversedCount += 1;
      }
    }
    expect(reversedCount).toBeGreaterThan(0);
    app.dispose();
  }
});

test("Dock 上下分屏与 2×2 视图选单场景", async () => {
  const app = await openScenario("dock-split-menu", VIEWPORTS[2], "light");
  await app.waitFor(byId(DOCK_IDS.viewMenu("left", "primary")));
  expect(app.shows(byId(DOCK_IDS.pane("left", "split")))).toBe(true);
  const pic = await captureCells(app, "dock-split-menu-120-light");
  if (pic) {
    const text = compact(allText(pic));
    expect(text).toContain("Files");
    expect(text).toContain("1/2");
    expect(text).toContain("─");
  }
  app.dispose();
});

test("Mermaid 原位渲染：就绪、生成中与解析失败回退", async () => {
  const app = await openScenario("mermaid", VIEWPORTS[2], "light");
  const isTerminal = !app.shows(byId(TOP_TABS_IDS.minimal));
  await app.waitUntil(() => {
    const text = app.texts().join("\n");
    return (
      text.includes("mermaid · 生成中") &&
      text.includes("mermaid · 源码回退") &&
      text.includes(
        isTerminal ? "mermaid · lovely-mermaid Unicode/CJK" : "mermaid · pele 矢量图",
      )
    );
  });
  expect(app.texts().some((text) => text.includes("解析失败或超出可用宽度"))).toBe(true);
  const pic = await captureCells(app, "mermaid-120-light");
  if (pic) {
    const text = compact(allText(pic));
    expect(text).toContain("解析失败或超出可用宽度");
    expect(text).toContain("mermaid·源码回退");
    expect(text).toContain("mermaid·生成中");
    expect(text).toMatch(/A/);
    expect(text).toMatch(/B/);
    const fallbackRow = pic.rows.find((row) =>
      row.some((cell) => cell.symbol.includes("解")),
    );
    expect(fallbackRow).not.toBeUndefined();
    expect(
      fallbackRow!.some((cell) => cell.symbol === "▎" || cell.symbol === "│"),
    ).toBe(true);
  }
  app.dispose();
});

test("非遮蔽浮层与决策卡/Surface/Follow-up/压缩展开行综合场景", async () => {
  const app = await openScenario("cards-overlay", VIEWPORTS[2], "light");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  const palette = app.layout(byId(OVERLAY_IDS.commandPalette));
  const inputArea = app.layout(byId(COMPOSER_IDS.inputArea));
  const composer = app.layout(byId(COMPOSER_IDS.root));
  const footer = app.layout(byId(FOOTER_IDS.root));
  expect(palette).not.toBeNull();
  expect(inputArea).not.toBeNull();
  expect(composer).not.toBeNull();
  expect(footer).not.toBeNull();
  expect(Math.abs(palette!.width - inputArea!.width)).toBeLessThan(1);
  expect(palette!.y + palette!.height).toBeLessThanOrEqual(inputArea!.y + 1);
  expect(rectsOverlap(palette!, composer!)).toBe(false);
  expect(rectsOverlap(palette!, footer!)).toBe(false);
  expect(app.shows(byId(SURFACE_CARD_IDS.card("surf_vis")))).toBe(true);
  expect(app.shows(byId(DECISION_CARD_IDS.card("dec_vis")))).toBe(true);
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_1")))).toBe(true);
  const texts = app.texts().join("\n");
  expect(texts).toContain("完成视口视觉验收");
  expect(texts).toContain("命令面板");
  expect(texts).toContain("批准");
  expect(texts).toContain("队列中的追问");
  const pic = await captureCells(app, "cards-overlay-120-light");
  if (pic) {
    const text = compact(allText(pic));
    expect(text).toContain("命令面板");
    expect(text).toContain("队列中的追问");
    expect(/[┌╭┏]/.test(allText(pic))).toBe(true);
    expect(app.layout(byId(COMPOSER_IDS.reservedSlot))?.height).toBe(16);
  }
  app.dispose();
});

test("TUI 已完成工具块带 success 左侧竖条且错误块保留语义竖条", async () => {
  const app = await openScenario("conversation-docks", VIEWPORTS[2], "light");
  const pic = await captureCells(app, "success-stripe-120-light");
  if (!pic) {
    app.dispose();
    return;
  }
  const diffRow = app.layout(byId(STREAM_IDS.diffRow("tool:tc_diff")));
  expect(diffRow).not.toBeNull();
  const x = Math.floor(diffRow!.x / LAYOUT.cellWidthPt);
  const y = Math.floor(diffRow!.y / LAYOUT.cellHeightPt);
  expect(["▎", "│"].includes(pic.rows[y][x]?.symbol ?? "")).toBe(true);
  app.dispose();
});
