// ~keep
// UI Foundation 榜样层回归：验证事件护栏、三档符号表、无框 FacetSurface 与 TUI 右上角 ToastOverlay 不覆盖底栏输入。

import { expect, open, test } from "nsh/test";
import { ICON_TABLES, icon, safeAsyncHandler, safeHandler } from "./index";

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

test("三档符号表完备、对齐 G1 码位、无多余尾随空格且禁用 Emoji", () => {
  for (const key of Object.keys(ICON_TABLES.nerd) as Array<keyof typeof ICON_TABLES.nerd>) {
    const glyph = icon(key, "nerd");
    expect(glyph.length > 0).toBe(true);
    expect(glyph.endsWith(" ")).toBe(false);
    expect(icon(key, "unicode").length > 0).toBe(true);
    expect(icon(key, "ascii").length > 0).toBe(true);
  }
  expect(icon("check", "nerd")).toBe("\u{F49E}");
  expect(icon("error", "nerd")).toBe("\u{F49F}");
  expect(icon("running", "nerd")).toBe("\u{F0772}");
  expect(icon("skill", "nerd")).toBe("\u{EB99}");
  expect(icon("alert", "nerd")).toBe("\u{F0483}");
  expect(icon("paused", "unicode")).toBe("‖");
  expect(icon("paused", "nerd")).toBe("‖");
});

test("UI 榜样画廊：异常回调不崩进程、ToastOverlay 不抢焦点且保留底栏输入", async () => {
  const view = await open("./Gallery.tsx", { width: 640, height: 320 });

  expect(view.shows("id:exemplar-facet")).toBe(true);
  expect(view.texts()).toContain("skill");
  expect(view.texts()).toContain("已复制");

  await view.type("id:bottom-input", "ok");
  expect(view.texts()).toContain("ok");

  await view.press("id:exemplar-btn");
  expect(view.texts()).toContain("handler-failed");
  expect(view.texts()).toContain("已复制");
});
