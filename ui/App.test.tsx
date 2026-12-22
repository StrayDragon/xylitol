import { expect, open, test } from "nsh/test";

test("boots to the placeholder root", async () => {
  const app = await open("./App.tsx");
  expect(app.texts()).toContain("xylitol");
});
