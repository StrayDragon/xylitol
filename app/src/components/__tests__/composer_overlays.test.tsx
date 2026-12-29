// ~keep
// 交互闭环回归：Composer 三色补全/粘贴折叠/历史、5 个单例弹层开-选-关-还焦、Follow-up 队列、ModelPicker 预检与 Dock 窄屏折叠。

import { expect, open, test } from "nsh/test";
import { APP_IDS } from "../../App";
import { ACTION_IDS } from "../../keymap";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type {
  ListProjectFilesRequest,
  ProjectFileEntry,
  SwitchModelRequest,
  SwitchModelResponse,
} from "../../protocol";
import { classifyMcpState } from "../mcpState";
import { byId } from "../../ui";
import { COMPOSER_IDS } from "../Composer";
import { DOCK_IDS } from "../DockContainer";
import { FOOTER_IDS } from "../Footer";
import { EMPTY_STATE_IDS } from "../EmptyState";
import { OVERLAY_IDS } from "../overlays/ids";
import { INSPECT_IDS } from "../inspect/ids";
import { TRANSCRIPT_IDS } from "../Transcript";
import { RUNNING_FIXTURE_IDS } from "./RunningFixture";
import { FORK_THREADS_FIXTURE_IDS } from "./ForkThreadsFixture";

const flush = async (): Promise<void> => {
  for (let index = 0; index < 8; index += 1) {
    await Promise.resolve();
  }
};

class RacingTransport extends MemoryMockTransport {
  filePending: Array<{ resolve: (rows: ProjectFileEntry[]) => void }> = [];
  modelPending: Array<{ resolve: () => void }> = [];

  async listProjectFiles(
    _req: ListProjectFilesRequest,
  ): Promise<ProjectFileEntry[]> {
    return await new Promise<ProjectFileEntry[]>((resolve) => {
      this.filePending.push({ resolve });
    });
  }

  async switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse> {
    if (!req.dry_run) return await super.switchModel(req);
    return await new Promise<SwitchModelResponse>((resolve) => {
      this.modelPending.push({
        resolve: () => {
          resolve({
            thread_id: req.thread_id,
            forked_thread_id: null,
            previous_model_id: "neutral",
            target_model_id: req.model_id,
            profile_name: req.profile_name ?? "default",
            reasoning_effort: req.reasoning_effort ?? null,
            active_reasoning_effort: req.reasoning_effort ?? null,
            recommended_mode: req.model_id === "alt-model" ? "handoff" : "in_place",
            resolved_mode: req.model_id === "alt-model" ? "handoff" : "in_place",
            dry_run: true,
            applied_immediately: false,
            effective_at: "none",
            tool_manifest_changed: req.model_id === "alt-model",
            cold_cache_est_tokens: 0,
          });
        },
      });
    });
  }
}

test("Composer 三色补全可采纳、Esc 保留草稿、历史上下与长粘贴折叠", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  expect(app.shows(byId(COMPOSER_IDS.root))).toBe(true);
  expect(app.shows(byId(COMPOSER_IDS.prompt))).toBe(true);

  await app.type(byId(COMPOSER_IDS.input), "/");
  await app.waitFor(byId(COMPOSER_IDS.completion));
  expect(app.texts().some((text) => text.includes("/inspect"))).toBe(true);
  await app.press(byId(COMPOSER_IDS.completionItem("inspect")));
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("/inspect ");

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "@store");
  await app.waitFor(byId(COMPOSER_IDS.completion));
  expect(app.texts().some((text) => text.includes("@app/src/store.ts"))).toBe(true);
  await app.press(byId(COMPOSER_IDS.completionItem("app/src/store.ts")));
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("@app/src/store.ts ");

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "$dev");
  await app.waitFor(byId(COMPOSER_IDS.completion));
  expect(app.texts().some((text) => text.includes("$xylitol-dev"))).toBe(true);

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/");
  await app.waitFor(byId(COMPOSER_IDS.completion));
  await app.keyboard.press("escape");
  expect(app.shows(byId(COMPOSER_IDS.completion))).toBe(false);
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("/");
  await app.keyboard.press("escape");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("/");
  await app.clear(byId(COMPOSER_IDS.input));

  await app.type(byId(COMPOSER_IDS.input), "第一条");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.clear(byId(COMPOSER_IDS.input));
  await app.keyboard.press("up");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("第一条");
  await app.keyboard.press("down");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("");

  const pasted = Array.from({ length: 12 }, (_, index) => `pasted-${index}`).join("\n");
  await app.paste(byId(COMPOSER_IDS.input), { text: pasted });
  expect(app.texts().some((text) => text.includes("粘贴文本 · 12 行"))).toBe(true);
  await app.press(byId(COMPOSER_IDS.pasteChipToggle("paste_1")));
  expect(app.texts().some((text) => text.includes("pasted-11"))).toBe(true);
});

test("CommandPalette 全量命令、保留键拒绝与 Dock 跨栏移动及窄屏回落闭环", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "草稿");
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));

  const paletteTexts = app.texts(byId(OVERLAY_IDS.commandPalette));
  for (const name of [
    "/new",
    "/threads",
    "/fork",
    "/model",
    "/compact",
    "/mcp",
    "/inspect",
    "/theme",
    "/dock",
    "/split",
    "/merge",
    "/help",
  ]) {
    expect(paletteTexts.some((text) => text.includes(name))).toBe(true);
  }
  expect(paletteTexts.some((text) => text.includes("/clear"))).toBe(false);

  await app.press(byId(OVERLAY_IDS.paletteShortcutsToggle));
  await app.waitFor(byId(OVERLAY_IDS.paletteShortcutInput));
  await app.type(byId(OVERLAY_IDS.paletteShortcutInput), "Ctrl+M");
  await app.press(byId(OVERLAY_IDS.paletteShortcutSave));
  expect(app.texts().some((text) => text.includes("禁止绑定"))).toBe(true);
  await app.press(byId(OVERLAY_IDS.paletteAction(ACTION_IDS.composerEditorModal)));
  const beforeBinding = app.texts(byId(OVERLAY_IDS.paletteCurrentBinding)).join("");
  await app.clear(byId(OVERLAY_IDS.paletteShortcutInput));
  await app.type(byId(OVERLAY_IDS.paletteShortcutInput), "ctrl+shift+p");
  await app.press(byId(OVERLAY_IDS.paletteShortcutSave));
  expect(app.texts().some((text) => text.includes("已更新"))).toBe(true);
  const afterBinding = app.texts(byId(OVERLAY_IDS.paletteCurrentBinding)).join("");
  expect(afterBinding !== beforeBinding).toBe(true);
  expect(afterBinding.length > 0).toBe(true);

  await app.press(byId(OVERLAY_IDS.paletteDock("threads")));
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);
  await app.waitFor(byId(DOCK_IDS.root("left")));
  expect(app.texts(byId(DOCK_IDS.root("left"))).some((text) => text.includes("nsh 跨端主干"))).toBe(true);

  await app.type(byId(DOCK_IDS.filter("left", "primary")), "zzz");
  expect(app.texts(byId(DOCK_IDS.threads("left"))).some((text) => text.includes("暂无会话"))).toBe(true);
  await app.clear(byId(DOCK_IDS.filter("left", "primary")));
  expect(app.texts(byId(DOCK_IDS.root("left"))).some((text) => text.includes("nsh 跨端主干"))).toBe(true);

  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock("inspect")));
  await app.waitFor(byId(DOCK_IDS.root("right")));
  expect(app.texts(byId(DOCK_IDS.root("right"))).some((text) => text.includes("Inspect 摘要"))).toBe(true);

  await app.press(byId(DOCK_IDS.move("left")));
  // ~keep 当前页插入目标栏首位并打开目标栏；源栏非空保留打开并选相邻页。
  expect(app.texts(byId(DOCK_IDS.capsule("right", "primary"))).join("")).toContain("Threads");
  expect(app.texts(byId(DOCK_IDS.capsule("left", "primary"))).join("")).toContain("MCP & Skills");
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(true);
});

test("Dock 空间不足时自动折叠并回落 C7c，不显示实体侧栏", async () => {
  const app = await open("../../../App.tsx", { width: 600, height: 640 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.press(byId(OVERLAY_IDS.paletteDock("threads")));
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  expect(app.shows(byId(DOCK_IDS.root("left")))).toBe(false);
  expect(app.shows(byId(DOCK_IDS.root("right")))).toBe(false);
});

test("HelpSheet 消费动态键位与命令，CommandPalette 自定义后 Esc 归还焦点", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "草稿");
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));

  await app.press(byId(OVERLAY_IDS.paletteShortcutsToggle));
  await app.waitFor(byId(OVERLAY_IDS.paletteShortcutInput));
  await app.press(byId(OVERLAY_IDS.paletteAction(ACTION_IDS.composerEditorModal)));
  await app.type(byId(OVERLAY_IDS.paletteShortcutInput), "ctrl+shift+p");
  await app.press(byId(OVERLAY_IDS.paletteShortcutSave));
  expect(app.texts().some((text) => text.includes("已更新"))).toBe(true);
  const customLabel = app.texts(byId(OVERLAY_IDS.paletteCurrentBinding)).join("");
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);
  await app.keyboard.press("a");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("草稿a");

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/help ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.helpSheet));
  expect(app.texts(byId(OVERLAY_IDS.helpSheet)).some((text) => text.includes("/help"))).toBe(true);
  expect(app.texts(byId(OVERLAY_IDS.helpSheet)).some((text) => text.includes("/clear"))).toBe(false);

  await app.press(byId(OVERLAY_IDS.helpTabShortcuts));
  await app.waitFor(byId(OVERLAY_IDS.helpShortcuts));
  const shortcutTexts = app.texts(byId(OVERLAY_IDS.helpShortcuts));
  expect(shortcutTexts.some((text) => text.includes("打开全屏编辑弹窗"))).toBe(true);
  expect(shortcutTexts.some((text) => text.includes(customLabel))).toBe(true);

  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.helpSheet))).toBe(false);
  await app.keyboard.press("z");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("z");
});

test("EditorModal 经 Ctrl+G 打开并显式占行，Esc 关闭归还输入焦点", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "编辑中的草稿");
  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModal));
  expect(app.shows(byId(OVERLAY_IDS.editorModalEditor))).toBe(true);
  expect(
    app.texts(byId(OVERLAY_IDS.editorModal)).some((text) => text.includes("Ctrl+Shift+[ / ]")),
  ).toBe(true);

  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.editorModal))).toBe(false);
  await app.keyboard.press("x");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("编辑中的草稿x");
});

test("ModelPicker 极简 2+3 布局与同契约/异契约预检闭环", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));

  expect(app.shows(byId(OVERLAY_IDS.modelLevels("neutral")))).toBe(true);
  expect(app.texts()).toContain("上下文窗口");
  expect(app.texts()).toContain("最大输出");
  expect(app.texts()).toContain("支持模态");
  expect(app.texts().some((text) => text.includes("128k tok"))).toBe(true);

  await app.waitFor(byId(OVERLAY_IDS.modelConfirmInplace));
  expect(
    app.texts(byId(OVERLAY_IDS.modelPreflight)).some((text) => text.includes("同工具契约")),
  ).toBe(true);

  await app.press(byId(OVERLAY_IDS.modelSelect("alt-model")));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmHandoff));
  expect(
    app.texts(byId(OVERLAY_IDS.modelPreflight)).some((text) => text.includes("工具集变更")),
  ).toBe(true);
  expect(app.shows(byId(OVERLAY_IDS.modelForkHandoff))).toBe(true);

  await app.press(byId(OVERLAY_IDS.modelSelect("neutral")));
  await app.waitFor(byId(OVERLAY_IDS.modelLevels("neutral")));
  await app.press(byId(OVERLAY_IDS.modelEffort("neutral", "high")));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmInplace));
  expect(
    app.texts(byId(OVERLAY_IDS.modelPreflight)).some((text) => text.includes("冷缓存重建")),
  ).toBe(true);

  await app.press(byId(OVERLAY_IDS.modelConfirmInplace));
  expect(app.shows(byId(OVERLAY_IDS.modelPicker))).toBe(false);
  expect(app.texts().some((text) => text.includes("已切换模型"))).toBe(true);

  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.modelPicker))).toBe(false);
  await app.keyboard.press("z");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("z");
});

test("ModelPicker Running 态展示排队预检并支持确认排队", async () => {
  const app = await open("./RunningFixture.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(RUNNING_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始运行");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmQueued));
  expect(
    app.texts(byId(OVERLAY_IDS.modelPreflight)).some((text) => text.includes("运行中排队")),
  ).toBe(true);
  await app.press(byId(OVERLAY_IDS.modelConfirmQueued));
  expect(app.shows(byId(OVERLAY_IDS.modelPicker))).toBe(false);
});

test("Follow-up 排队、编辑、删除、插队与暂停恢复闭环", async () => {
  const app = await open("./RunningFixture.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(RUNNING_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始运行");
  await app.submit(byId(EMPTY_STATE_IDS.input));

  await app.type(byId(COMPOSER_IDS.input), "队列一");
  await app.keyboard.press("alt+enter");
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_1")))).toBe(true);
  expect(app.texts(byId(COMPOSER_IDS.followupItem("follow_1"))).join("")).toContain("队列一");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("");

  await app.type(byId(COMPOSER_IDS.input), "队列二");
  await app.keyboard.press("alt+enter");
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_2")))).toBe(true);

  await app.press(byId(COMPOSER_IDS.followupEdit("follow_1")));
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_1")))).toBe(false);
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("队列一");
  await app.clear(byId(COMPOSER_IDS.input));
  await app.press(byId(COMPOSER_IDS.followupRemove("follow_2")));
  expect(app.shows(byId(COMPOSER_IDS.followupItem("follow_2")))).toBe(false);

  await app.type(byId(COMPOSER_IDS.input), "队列三");
  await app.keyboard.press("alt+enter");
  await app.type(byId(COMPOSER_IDS.input), "队列四");
  await app.keyboard.press("alt+enter");
  await app.keyboard.press("mod+shift+enter");
  expect(app.texts().some((text) => text.includes("队列三"))).toBe(true);

  await app.keyboard.press("escape");
  await app.waitFor(byId(COMPOSER_IDS.followupPaused));
  expect(app.texts(byId(COMPOSER_IDS.followupPaused)).join("")).toContain("自动出队已暂停");
  expect(app.texts().some((text) => text.includes("\u23F8"))).toBe(false);

  await app.press(byId(COMPOSER_IDS.followupResume));
  expect(app.shows(byId(COMPOSER_IDS.followupPaused))).toBe(false);
  expect(app.texts().some((text) => text.includes("队列四"))).toBe(true);
});

test("ThreadsAndMcp 扁平会话、Fork 源标、搜索与 5 态 MCP 面板闭环", async () => {
  const app = await open("./ForkThreadsFixture.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(FORK_THREADS_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/threads ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));

  expect(app.shows(byId(OVERLAY_IDS.threadRow("th_local_1")))).toBe(true);
  expect(app.shows(byId(OVERLAY_IDS.threadRow("th_fork_1")))).toBe(true);
  expect(app.texts(byId(OVERLAY_IDS.threadForkSource("th_fork_1"))).join("")).toContain("Fork 自 th_local_1");

  for (const label of ["就绪", "启动中", "需要授权", "降级", "失败"]) {
    expect(app.texts().some((text) => text.includes(label))).toBe(true);
  }
  expect(app.texts(byId(OVERLAY_IDS.mcpRow("s_connecting"))).join("")).toContain("启动中");
  expect(app.texts(byId(OVERLAY_IDS.mcpRow("s_disabled"))).join("")).toContain("降级");
  expect(app.texts(byId(OVERLAY_IDS.mcpRow("s_failed"))).join("")).toContain("失败");

  expect(app.shows(byId(OVERLAY_IDS.threadsSearch))).toBe(true);
  await app.type(byId(OVERLAY_IDS.threadsSearch), "分叉");
  expect(app.shows(byId(OVERLAY_IDS.threadRow("th_fork_1")))).toBe(true);
  expect(app.shows(byId(OVERLAY_IDS.threadRow("th_local_1")))).toBe(false);

  await app.press(byId(OVERLAY_IDS.threadRow("th_fork_1")));
  expect(app.shows(byId(OVERLAY_IDS.threadsAndMcp))).toBe(false);
  await app.keyboard.press("a");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("a");

  await app.clear(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/threads ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  expect(app.accessibility(byId(OVERLAY_IDS.threadRow("th_fork_1")))?.selected).toBe(true);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.threadsAndMcp))).toBe(false);
  await app.keyboard.press("y");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("y");
});

test("Store 薄动作：putCasBlob 只读、禁本地路径、16MiB 上限与成功返回 CasRef", async () => {
  const viewerStore = createAppStore(
    new MemoryMockTransport({
      actor_id: "invite:viewer",
      role: "viewer",
      scope: { kind: "all" },
      invite_id: "viewer",
    }),
  );
  await viewerStore.bootstrap();
  expect(
    await viewerStore.putCasBlob({ data_base64: btoa("x"), content_type: "text/plain" }),
  ).toBeNull();
  expect(
    viewerStore.toasts().some((toast) => toast.variant === "error" && toast.message.includes("只读")),
  ).toBe(true);
  viewerStore.dispose();

  const store = createAppStore(new MemoryMockTransport());
  await store.bootstrap();
  expect(
    await store.putCasBlob({ local_path: "a.png", content_type: "image/png" }),
  ).toBeNull();
  expect(store.toasts().some((toast) => toast.message.includes("本地路径"))).toBe(true);

  const oversized = "A".repeat(24 * 1024 * 1024);
  expect(
    await store.putCasBlob({ data_base64: oversized, content_type: "text/plain" }),
  ).toBeNull();
  expect(store.toasts().some((toast) => toast.message.includes("16 MiB"))).toBe(true);

  const ok = await store.putCasBlob({
    data_base64: btoa("hello"),
    content_type: "text/plain",
    filename: "hello.txt",
  });
  expect(ok).toBeTruthy();
  expect(ok?.byte_len).toBe(5);
  store.dispose();
});

test("补全候选与模型预检按单调序号/查询键丢弃乱序旧结果", async () => {
  const transport = new RacingTransport();
  const store = createAppStore(transport);
  await store.bootstrap();

  const firstFiles = store.listProjectFiles("store");
  const secondFiles = store.listProjectFiles("transport");
  expect(transport.filePending.length).toBe(2);
  transport.filePending[1].resolve([{ path: "app/src/transport.ts" }]);
  await flush();
  expect(store.completionFiles()[0].path).toBe("app/src/transport.ts");
  transport.filePending[0].resolve([{ path: "app/src/store.ts" }]);
  await flush();
  expect(store.completionFiles()[0].path).toBe("app/src/transport.ts");
  await firstFiles;
  await secondFiles;

  const firstPreview = store.previewModelSwitch("neutral", "high");
  const secondPreview = store.previewModelSwitch("alt-model", "");
  expect(transport.modelPending.length).toBe(2);
  transport.modelPending[1].resolve();
  await flush();
  expect(store.modelPreflight()?.modelId).toBe("alt-model");
  transport.modelPending[0].resolve();
  await flush();
  expect(store.modelPreflight()?.modelId).toBe("alt-model");
  expect(await firstPreview).toBeNull();
  expect((await secondPreview)?.modelId).toBe("alt-model");
  store.dispose();
});

test("快捷键入库仅拒绝终端保留键 Ctrl+M，MCP 五态归类完备", async () => {
  const store = createAppStore(new MemoryMockTransport());
  await store.bootstrap();
  const rejected = store.setKeybinding(ACTION_IDS.composerEditorModal, "Ctrl+M");
  expect(rejected.valid).toBe(false);
  expect(rejected.reason ?? "").toContain("禁止绑定");
  const acceptedG = store.setKeybinding(ACTION_IDS.composerEditorModal, "ctrl+g");
  expect(acceptedG.valid).toBe(true);
  const accepted = store.setKeybinding(ACTION_IDS.composerEditorModal, "ctrl+shift+p");
  expect(accepted.valid).toBe(true);
  expect(accepted.normalized).toBe("ctrl+shift+p");
  expect(
    store
      .keybindings()
      .some(
        (row) =>
          row.actionId === ACTION_IDS.composerEditorModal &&
          row.binding === "ctrl+shift+p",
      ),
  ).toBe(true);
  store.dispose();

  expect(classifyMcpState({ server_id: "a", phase: "ready", tool_count: 1, generation: 1 })).toBe(
    "ready",
  );
  expect(
    classifyMcpState({ server_id: "b", phase: "connecting", tool_count: 0, generation: 1 }),
  ).toBe("starting");
  expect(
    classifyMcpState({ server_id: "c", phase: "needs_auth", tool_count: 0, generation: 1 }),
  ).toBe("needs_auth");
  expect(
    classifyMcpState({
      server_id: "d",
      phase: "ready",
      tool_count: 0,
      generation: 1,
      last_error: "err",
    }),
  ).toBe("degraded");
  expect(
    classifyMcpState({ server_id: "e", phase: "disabled", tool_count: 0, generation: 1 }),
  ).toBe("degraded");
  expect(
    classifyMcpState({ server_id: "f", phase: "failed", tool_count: 0, generation: 1 }),
  ).toBe("failed");
});

test("EmptyState 直接响应 /model 命令，且模态弹窗不泄漏底层 Composer 键位", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "/model");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.modelPicker))).toBe(false);

  await app.type(byId(EMPTY_STATE_IDS.input), "开始对话");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "草稿内容");
  await app.keyboard.press("ctrl+g");
  await app.waitFor(byId(OVERLAY_IDS.editorModal));
  expect(
    app.texts(byId(OVERLAY_IDS.editorModal)).some((text) => text.includes("折叠/展开代码块")),
  ).toBe(true);
  await app.keyboard.press("alt+enter");
  expect(app.shows(byId(COMPOSER_IDS.followupQueue))).toBe(false);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.editorModal))).toBe(false);
  expect(app.value(byId(COMPOSER_IDS.input))).toContain("草稿内容");
});

test("EmptyState 输入 / 展示命令补全，采纳后仍可一次回车执行完整命令", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "/");
  await app.waitFor(byId(EMPTY_STATE_IDS.completion));
  expect(app.texts(byId(EMPTY_STATE_IDS.completion)).some((text) => text.includes("/model"))).toBe(
    true,
  );
  await app.keyboard.press("escape");
  expect(app.shows(byId(EMPTY_STATE_IDS.completion))).toBe(false);
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toBe("/");

  await app.clear(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(EMPTY_STATE_IDS.input), "/");
  await app.waitFor(byId(EMPTY_STATE_IDS.completion));
  await app.press(byId(EMPTY_STATE_IDS.completionItem("model")));
  expect(app.value(byId(EMPTY_STATE_IDS.input))).toBe("/model ");

  await app.clear(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(EMPTY_STATE_IDS.input), "/model");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.modelPicker))).toBe(false);
  app.dispose();
});

test("Esc 分级同步：关闭 imageLightbox 保留草稿，Toast 只走显式关闭或超时", async () => {
  const store = createAppStore(new MemoryMockTransport());
  await store.bootstrap();
  store.setComposerDraft("保留草稿");
  store.openLightbox("lb_1", "data:image/png;base64,iVBORw0KGgo=", "预览");
  expect(store.nav().overlay).toBe("imageLightbox");
  store.dispatchNav({ type: "ESC" });
  expect(store.nav().overlay).toBe("none");
  expect(store.lightbox()).toBeNull();
  expect(store.composerDraft()).toBe("保留草稿");

  store.dispatchNav({ type: "ESC" });
  expect(store.composerDraft()).toBe("保留草稿");

  const toastId = store.pushToast("提示", "info", 0);
  expect(store.nav().toast).toBe("visible");
  expect(store.toasts().length).toBe(1);
  store.dispatchNav({ type: "ESC" });
  expect(store.nav().toast).toBe("visible");
  expect(store.toasts().length).toBe(1);
  store.dismissToast(toastId);
  expect(store.nav().toast).toBe("idle");
  expect(store.toasts().length).toBe(0);
  store.dispose();
});

test("CommandPalette 上下键移动高亮且 Enter 执行高亮命令", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);
  app.dispose();
});

test("ModelPicker 经上下键选择模型并由 Enter 触发预检确认", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/model ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.modelPicker));
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmInplace));
  await app.keyboard.press("down");
  await app.waitFor(byId(OVERLAY_IDS.modelConfirmHandoff));
  expect(app.accessibility(byId(OVERLAY_IDS.modelSelect("alt-model")))?.selected).toBe(true);
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.modelPicker)));
  expect(app.texts().some((text) => text.includes("已切换模型"))).toBe(true);
  app.dispose();
});

test("ThreadsAndMcp 搜索框 Enter 打开高亮会话", async () => {
  const app = await open("./ForkThreadsFixture.tsx", { width: 1600, height: 900 });
  expect(app.shows(byId(FORK_THREADS_FIXTURE_IDS.root))).toBe(true);
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.type(byId(COMPOSER_IDS.input), "/threads ");
  await app.submit(byId(COMPOSER_IDS.input));
  await app.waitFor(byId(OVERLAY_IDS.threadsAndMcp));
  await app.type(byId(OVERLAY_IDS.threadsSearch), "分叉");
  await app.keyboard.press("enter");
  await app.waitUntil(() => !app.shows(byId(OVERLAY_IDS.threadsAndMcp)));
  app.dispose();
});

function framesOverlap(
  a: { x: number; y: number; width: number; height: number },
  b: { x: number; y: number; width: number; height: number },
): boolean {
  return (
    a.x < b.x + b.width &&
    a.x + a.width > b.x &&
    a.y < b.y + b.height &&
    a.y + a.height > b.y
  );
}

test("输入区锚定浮层与 1 行保留槽：等宽清晰、不遮输入区/底栏、不挤占对话流且补全不抢焦", async () => {
  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.type(byId(EMPTY_STATE_IDS.input), "开始");
  await app.submit(byId(EMPTY_STATE_IDS.input));
  await app.waitFor(byId(COMPOSER_IDS.inputArea));

  const inputArea = app.layout(byId(COMPOSER_IDS.inputArea));
  const slot = app.layout(byId(COMPOSER_IDS.reservedSlot));
  const composer = app.layout(byId(COMPOSER_IDS.root));
  const footer = app.layout(byId(FOOTER_IDS.root));
  expect(inputArea).not.toBeNull();
  expect(slot).not.toBeNull();
  expect(composer).not.toBeNull();
  expect(footer).not.toBeNull();
  expect(slot!.height).toBeGreaterThanOrEqual(16);
  expect(slot!.height).toBeLessThanOrEqual(24);
  expect(slot!.y).toBe(inputArea!.y);

  const transcriptBefore = app.layout(byId(TRANSCRIPT_IDS.root));
  expect(transcriptBefore).not.toBeNull();
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  const palette = app.layout(byId(OVERLAY_IDS.commandPalette));
  expect(palette).not.toBeNull();
  expect(Math.abs(palette!.width - inputArea!.width)).toBeLessThan(1);
  expect(Math.abs(palette!.x - inputArea!.x)).toBeLessThan(1);
  expect(palette!.y + palette!.height).toBeLessThanOrEqual(inputArea!.y + 1);
  expect(framesOverlap(palette!, composer!)).toBe(false);
  expect(framesOverlap(palette!, footer!)).toBe(false);
  expect(app.layout(byId(TRANSCRIPT_IDS.root))).toEqual(transcriptBefore);

  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);

  const transcriptBeforeCompletion = app.layout(byId(TRANSCRIPT_IDS.root));
  await app.type(byId(COMPOSER_IDS.input), "/");
  await app.waitFor(byId(COMPOSER_IDS.completion));
  const completion = app.layout(byId(COMPOSER_IDS.completion));
  expect(completion).not.toBeNull();
  expect(Math.abs(completion!.width - inputArea!.width)).toBeLessThan(1);
  expect(completion!.y + completion!.height).toBeLessThanOrEqual(inputArea!.y + 1);
  expect(framesOverlap(completion!, composer!)).toBe(false);
  expect(app.layout(byId(TRANSCRIPT_IDS.root))).toEqual(transcriptBeforeCompletion);
  await app.keyboard.press("m");
  expect(app.value(byId(COMPOSER_IDS.input))).toBe("/m");
});

test("无输入区锚点的只读 Viewer 与 S3_Inspect 打开 CommandPalette/HelpSheet 降级到底部且不遮 Footer", async () => {
  const viewer = await open("../../../App.tsx", {
    width: 1600,
    height: 900,
    storage: {
      "xylitol.preview.principal": JSON.stringify({
        actor_id: "invite:inv_overlay",
        role: "viewer",
        scope: { kind: "all" },
        invite_id: "inv_overlay",
      }),
    },
  });
  await viewer.waitFor(byId(APP_IDS.shell));
  expect(viewer.shows(byId(COMPOSER_IDS.input))).toBe(false);
  expect(viewer.shows(byId(EMPTY_STATE_IDS.input))).toBe(false);
  const viewerFooter = viewer.layout(byId(FOOTER_IDS.root));
  expect(viewerFooter).not.toBeNull();
  await viewer.keyboard.press("mod+k");
  await viewer.waitFor(byId(OVERLAY_IDS.commandPalette));
  expect(viewer.shows(byId(OVERLAY_IDS.commandPalette))).toBe(true);
  const viewerPalette = viewer.layout(byId(OVERLAY_IDS.commandPalette));
  expect(viewerPalette).not.toBeNull();
  expect(framesOverlap(viewerPalette!, viewerFooter!)).toBe(false);
  expect(viewerPalette!.y + viewerPalette!.height).toBeLessThanOrEqual(viewerFooter!.y + 1);
  await viewer.type(byId(OVERLAY_IDS.paletteSearch), "help");
  await viewer.press(byId(OVERLAY_IDS.paletteCommand("help")));
  await viewer.waitFor(byId(OVERLAY_IDS.helpSheet));
  expect(viewer.shows(byId(OVERLAY_IDS.helpSheet))).toBe(true);
  await viewer.keyboard.press("escape");
  expect(viewer.shows(byId(OVERLAY_IDS.helpSheet))).toBe(false);
  viewer.dispose();

  const app = await open("../../../App.tsx", { width: 1600, height: 900 });
  await app.waitFor(byId(APP_IDS.shell));
  await app.waitFor(byId(EMPTY_STATE_IDS.input));
  await app.keyboard.press("alt+1");
  await app.waitFor(byId(INSPECT_IDS.workspace));
  expect(app.shows(byId(EMPTY_STATE_IDS.input))).toBe(false);
  const inspectFooter = app.layout(byId(FOOTER_IDS.root));
  expect(inspectFooter).not.toBeNull();
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(true);
  const inspectPalette = app.layout(byId(OVERLAY_IDS.commandPalette));
  expect(inspectPalette).not.toBeNull();
  expect(framesOverlap(inspectPalette!, inspectFooter!)).toBe(false);
  expect(inspectPalette!.y + inspectPalette!.height).toBeLessThanOrEqual(inspectFooter!.y + 1);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.commandPalette))).toBe(false);
  await app.keyboard.press("mod+k");
  await app.waitFor(byId(OVERLAY_IDS.commandPalette));
  await app.type(byId(OVERLAY_IDS.paletteSearch), "help");
  await app.press(byId(OVERLAY_IDS.paletteCommand("help")));
  await app.waitFor(byId(OVERLAY_IDS.helpSheet));
  expect(app.shows(byId(OVERLAY_IDS.helpSheet))).toBe(true);
  await app.keyboard.press("escape");
  expect(app.shows(byId(OVERLAY_IDS.helpSheet))).toBe(false);
  app.dispose();
});
