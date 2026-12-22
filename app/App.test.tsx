// ~keep
// 无头单测覆盖：空态同帧退场、里程碑卡片折叠状态切换、审批 → Diff 卡切换。

import { expect, open, test } from "nsh/test";

const GOAL = "目标 跑通 nsh TUI 与 Web 同源最小链路";

test("空态在首条输入后同帧退场并切入对话流", async () => {
  const app = await open("./App.tsx");

  expect(app.shows("id:empty-state")).toBe(true);
  expect(app.texts()).toContain("[[Workspace]]");

  await app.type("id:empty-input", "跑通链路");
  await app.submit("id:empty-input");

  expect(app.shows("id:empty-state")).toBe(false);
  expect(app.shows("id:transcript")).toBe(true);
  expect(app.texts()).toContain("跑通链路");
});

test("里程碑卡片默认折叠，按下后展开 artifacts", async () => {
  const app = await open("./App.tsx");
  await app.type("id:empty-input", "看看里程碑");
  await app.submit("id:empty-input");

  expect(app.shows("id:epoch-card")).toBe(true);
  expect(app.texts()).toContain("▸");
  expect(app.texts()).not.toContain(GOAL);

  await app.press("id:epoch-trigger");

  expect(app.texts()).toContain("▾");
  expect(app.texts()).not.toContain("▸");
  expect(app.texts()).toContain(GOAL);

  await app.press("id:epoch-trigger");

  expect(app.texts()).toContain("▸");
  expect(app.texts()).not.toContain(GOAL);
});

test("审批卡批准后切到 Diff 卡，挂起卡不再显示", async () => {
  const app = await open("./App.tsx");
  await app.type("id:empty-input", "改一下 Footer");
  await app.submit("id:empty-input");

  expect(app.shows("id:surface-card")).toBe(true);
  expect(app.texts()).toContain("允许写入工作区？");
  expect(app.shows("id:approval-approve")).toBe(true);

  await app.press("id:approval-approve");

  expect(app.shows("id:surface-card")).toBe(true);
  expect(app.texts()).not.toContain("允许写入工作区？");
  expect(app.texts()).toContain("app/src/components/Footer.tsx");
  expect(app.shows("id:approval-approve")).toBe(false);
});
