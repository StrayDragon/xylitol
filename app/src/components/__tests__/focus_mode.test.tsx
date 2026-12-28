// ~keep
// 焦点模式回归：默认输入框优先，Tab 留在输入框；F6 进入选择模式。

import { expect, open, test } from "nsh/test";
import { byId } from "../../ui";
import { COMPOSER_IDS } from "../Composer";
import { EMPTY_STATE_IDS } from "../EmptyState";

test("输入框优先焦点：Tab/Shift+Tab 留在输入框，F6 切换选择模式", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  const emptyInput = byId(EMPTY_STATE_IDS.input);
  await app.type(emptyInput, "abc");
  await app.keyboard.press("tab");
  await app.keyboard.press("shift+tab");
  await app.keyboard.press("x");
  expect(app.value(emptyInput)).toBe("abcx");

  await app.clear(emptyInput);
  await app.type(emptyInput, "开始");
  await app.submit(emptyInput);
  await app.waitFor(byId(COMPOSER_IDS.input));
  const input = byId(COMPOSER_IDS.input);
  await app.keyboard.press("a");
  expect(app.value(input)).toBe("a");
  await app.clear(input);
  await app.type(input, "hello");
  await app.keyboard.press("tab");
  await app.keyboard.press("shift+tab");
  await app.keyboard.press("y");
  expect(app.value(input)).toBe("helloy");

  await app.keyboard.press("f6");
  await app.keyboard.press("z");
  expect(app.value(input)).toBe("helloy");
  await app.keyboard.press("f6");
  await app.keyboard.press("q");
  expect(app.value(input)).toBe("helloyq");
  app.dispose();
});
