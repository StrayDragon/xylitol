// ~keep
// UI Foundation 榜样层回归：验证事件护栏、三档符号表、Tabs、CollapsibleRow、无框 FacetSurface 与 TUI 右上角 ToastOverlay 不覆盖底栏输入。

import { expect, open, test } from "nsh/test";
import { ICON_TABLES, byId, icon, safeAsyncHandler, safeHandler } from "./index";
import { iconSvgMarkup } from "./Icon";
import { GALLERY_IDS } from "./Gallery";
import { TABS_IDS } from "./Tabs";

test("safeHandler 与 safeAsyncHandler 捕获同步与异步异常不向外抛出", async () => {
  const errors: string[] = [];
  const syncFn = safeHandler(
    () => {
      throw new Error("boom-sync");
    },
    (msg) => errors.push(msg),
  );
  syncFn();

  const asyncFn = safeAsyncHandler(
    async () => {
      throw new Error("boom-async");
    },
    (msg) => errors.push(msg),
  );
  asyncFn();
  await Promise.resolve();
  await Promise.resolve();

  expect(errors).toEqual(["boom-sync", "boom-async"]);
});

test("三档符号表完备、对齐 G1 码位、无多余尾随空格且机械禁用 Emoji", () => {
  const emojiPresentation = /[\p{Emoji_Presentation}\uFE0F\u23E9-\u23FA]/u;
  for (const key of Object.keys(ICON_TABLES.nerd) as Array<keyof typeof ICON_TABLES.nerd>) {
    for (const tier of ["nerd", "unicode", "ascii"] as const) {
      const glyph = icon(key, tier);
      expect(glyph.length > 0).toBe(true);
      expect(glyph.endsWith(" ")).toBe(false);
      expect(emojiPresentation.test(glyph)).toBe(false);
    }
  }
  expect(icon("check", "nerd")).toBe("\u{F49E}");
  expect(icon("error", "nerd")).toBe("\u{F52F}");
  expect(icon("running", "nerd")).toBe("\u{F0772}");
  expect(icon("skill", "nerd")).toBe("\u{EC10}");
  expect(icon("alert", "nerd")).toBe("\u{F0ECC}");
  expect(icon("prompt", "nerd")).toBe("\u{EAB6}");
  expect(icon("agent", "nerd")).toBe("\u{EAB6}");
  expect(icon("paused", "unicode")).toBe("‖");
  expect(icon("paused", "nerd")).toBe("‖");
  expect(icon("dockLeft", "nerd")).toBe("\u{F10AA}");
  expect(icon("dockRight", "nerd")).toBe("\u{F10AB}");
  expect(icon("dockLeftOpen", "nerd")).toBe(icon("dockLeft", "nerd"));
  expect(icon("dockRightOpen", "nerd")).toBe(icon("dockRight", "nerd"));
  expect(icon("dockLeft", "unicode")).toBe("◧");
  expect(icon("dockLeftOpen", "unicode")).toBe("◩");
  expect(icon("dockViews", "unicode")).toBe("≡");
  expect(icon("dockRight", "unicode")).toBe("◨");
  expect(icon("dockRightOpen", "unicode")).toBe("◪");
  expect(icon("dockLeft", "ascii")).toBe("[| ]");
  expect(icon("dockLeftOpen", "ascii")).toBe("[<|]");
  expect(icon("dockRight", "ascii")).toBe("[ |]");
  expect(icon("dockRightOpen", "ascii")).toBe("[|>]");
  expect(icon("close", "nerd")).toBe("\u{EA76}");
  expect(icon("close", "unicode")).toBe("×");
  expect(icon("moveRight", "nerd")).toBe("\u{F0054}");
  expect(icon("moveRight", "unicode")).toBe("→");
  expect(icon("moveLeft", "nerd")).toBe("\u{F004D}");
  expect(icon("moveLeft", "unicode")).toBe("←");
});

test("Dock SVG 几何：闭合外框分隔线、打开态侧栏半透明填色且无箭头", () => {
  const left = iconSvgMarkup("dockLeft");
  const right = iconSvgMarkup("dockRight");
  expect(left).toContain("M6.5 2.5V13.5");
  expect(right).toContain("M9.5 2.5V13.5");
  expect(left).not.toContain("5.8 8");
  expect(right).not.toContain("10.2 8");
  expect(left).not.toContain("fill-opacity");
  expect(right).not.toContain("fill-opacity");

  const leftOpen = iconSvgMarkup("dockLeftOpen");
  const rightOpen = iconSvgMarkup("dockRightOpen");
  expect(leftOpen).toContain(
    '<path d="M3.5 2.5H6.5V13.5H3.5A1.5 1.5 0 0 1 2 12V4A1.5 1.5 0 0 1 3.5 2.5Z" fill="currentColor" fill-opacity="0.3" stroke="none"/>',
  );
  expect(rightOpen).toContain(
    '<path d="M9.5 2.5H12.5A1.5 1.5 0 0 1 14 4V12A1.5 1.5 0 0 1 12.5 13.5H9.5Z" fill="currentColor" fill-opacity="0.3" stroke="none"/>',
  );
  expect(leftOpen).not.toContain("<rect");
  expect(rightOpen).not.toContain("<rect");
  expect(leftOpen).toContain("M6.5 2.5V13.5");
  expect(rightOpen).toContain("M9.5 2.5V13.5");
  expect(leftOpen).not.toContain("5.8 8");
  expect(rightOpen).not.toContain("10.2 8");
});

test("UI 榜样画廊：Tabs / CollapsibleRow / 6 色相带与符号表、异常回调不崩进程、ToastOverlay 不抢焦点", async () => {
  const view = await open("./Gallery.tsx", { width: 720, height: 1000 });

  expect(view.shows(byId(GALLERY_IDS.tabs))).toBe(true);
  expect(view.shows(byId(GALLERY_IDS.exemplarFacet))).toBe(true);
  expect(view.shows(byId(GALLERY_IDS.tones))).toBe(true);
  expect(view.shows(byId(GALLERY_IDS.icons))).toBe(true);
  expect(view.texts()).toContain("skill");
  expect(view.texts()).toContain("warning");
  expect(view.texts()).toContain("paused");
  expect(view.texts()).toContain("已复制");
  expect(view.shows(byId(GALLERY_IDS.resize))).toBe(true);
  expect(view.shows(byId(GALLERY_IDS.menuTrigger))).toBe(true);
  expect(view.shows(byId(GALLERY_IDS.gridMenuTrigger))).toBe(true);
  await view.press(byId(GALLERY_IDS.dialogOpen));
  await view.waitFor(byId(GALLERY_IDS.dialog));
  await view.keyboard.press("escape");
  expect(view.shows(byId(GALLERY_IDS.dialog))).toBe(false);

  await view.press(byId(TABS_IDS.tab("payload")));
  expect(view.texts()).toContain("payload");

  expect(view.texts()).not.toContain("展开正文内容");
  await view.press(byId(GALLERY_IDS.collapsibleTrigger));
  expect(view.texts()).toContain("展开正文内容");

  await view.type(byId(GALLERY_IDS.bottomInput), "ok");
  expect(view.texts()).toContain("ok");

  await view.press(byId(GALLERY_IDS.exemplarBtn));
  expect(view.texts()).toContain("handler-failed");
  expect(view.texts()).toContain("已复制");

  expect(view.texts()).toContain("未勾选");
  await view.press(byId(GALLERY_IDS.checkbox));
  expect(view.texts()).toContain("已勾选");
});
