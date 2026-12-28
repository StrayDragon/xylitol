// ~keep
// 输入键位回归：各端输入习惯、Esc 保留草稿与 Ctrl+G 编辑弹窗。

import { expect, open, test, type App } from "nsh/test";
import { byId } from "../../ui";
import { COMPOSER_IDS } from "../Composer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { TOP_TABS_IDS } from "../TopTabs";
import { OVERLAY_IDS } from "../overlays/ids";

function isTerminalUi(app: App): boolean {
  return !app.shows(byId(TOP_TABS_IDS.minimal));
}

async function enterConversation(app: App): Promise<void> {
  await app.waitFor(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
}

test("S1 输入：Esc 保留草稿；TUI 支持行编辑与 Ctrl+C 清空，Web/GUI 使用原生选择与复制", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  const input = byId(EMPTY_STATE_IDS.input);
  if (isTerminalUi(app)) {
    await app.type(input, "abc");
    await app.keyboard.press("left");
    await app.keyboard.press("left");
    await app.keyboard.press("ctrl+e");
    await app.keyboard.press("d");
    expect(app.value(input)).toBe("abcd");

    await app.keyboard.press("ctrl+a");
    await app.keyboard.press("x");
    expect(app.value(input)).toBe("xabcd");
    await app.keyboard.press("ctrl+e");
    await app.keyboard.press("ctrl+u");
    expect(app.value(input)).toBe("");

    await app.type(input, "第一行");
    await app.keyboard.press("ctrl+j");
    await app.type(input, "第二行");
    await app.keyboard.press("ctrl+u");
    expect(app.value(input)).toBe("第一行\n");

    await app.type(input, "保留草稿");
    await app.keyboard.press("escape");
    expect(app.value(input)).toBe("第一行\n保留草稿");
    await app.keyboard.press("ctrl+c");
    expect(app.value(input)).toBe("");
  } else {
    await app.type(input, "abc");
    await app.keyboard.press("mod+a");
    await app.keyboard.press("x");
    expect(app.value(input)).toBe("x");

    await app.keyboard.press("escape");
    expect(app.value(input)).toBe("x");
    await app.keyboard.press("mod+c");
    expect(app.value(input)).toBe("x");
  }
  app.dispose();
});

test("S2 输入：Ctrl+G 打开内置编辑器，输入框遵循各端编辑与复制习惯", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await enterConversation(app);
  const input = byId(COMPOSER_IDS.input);
  await app.type(input, "hello");
  await app.keyboard.press("ctrl+e");
  await app.keyboard.press("x");
  expect(app.value(input)).toBe("hellox");

  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModal));
  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.input));
  expect(app.value(input)).toBe("hellox");

  if (isTerminalUi(app)) {
    await app.keyboard.press("ctrl+c");
    expect(app.value(input)).toBe("");
    expect(app.shows(byId(COMPOSER_IDS.root))).toBe(true);
  } else {
    await app.keyboard.press("mod+c");
    expect(app.value(input)).toBe("hellox");
  }
  app.dispose();
});

test("运行中 Ctrl+C：TUI 先清空内容再取消运行，Web/GUI 使用原生复制", async () => {
  const app = await open("./RunningFixture.tsx", { width: 1600, height: 1100 });
  const terminal = isTerminalUi(app);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始运行");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
  const input = byId(COMPOSER_IDS.input);
  await app.type(input, "临时草稿");
  if (terminal) {
    await app.keyboard.press("ctrl+c");
    expect(app.value(input)).toBe("");
    expect(app.texts().some((text) => text.includes("轮次已取消"))).toBe(false);
    await app.keyboard.press("ctrl+c");
    await app.waitUntil(() => app.texts().some((text) => text.includes("轮次已取消")));
  } else {
    await app.keyboard.press("mod+c");
    expect(app.value(input)).toBe("临时草稿");
    expect(app.texts().some((text) => text.includes("轮次已取消"))).toBe(false);
  }
  app.dispose();
});
