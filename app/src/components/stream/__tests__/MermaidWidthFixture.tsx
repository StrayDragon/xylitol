// ~keep
// Mermaid 宽度、流式增量与明暗主题夹具：本地同步双引擎真实渲染，验证旧图保留、峰值防抖、闭合收敛与 --pele-* 主题联动。

import { colorScheme, mount, platform, Text, View } from "nsh";
import {
  mermaidOpenKey,
  mermaidUiKey,
} from "../../../mermaidDocument";
import { peleThemeVars } from "../../../mermaid";
import type { FactEnvelope } from "../../../protocol";
import { createAppStore } from "../../../store";
import { MemoryMockTransport } from "../../../transport";
import { Button } from "../../../ui";
import { Transcript } from "../../Transcript";

export const MERMAID_WIDTH_FIXTURE_IDS = {
  root: "mermaid-width-fixture",
  resize: "mermaid-width-fixture-resize",
  release: "mermaid-width-fixture-release",
  calls: "mermaid-width-fixture-calls",
  platform: "mermaid-width-fixture-platform",
  close: "mermaid-width-fixture-close",
  theme: "mermaid-width-fixture-theme",
  themeVars: "mermaid-width-fixture-theme-vars",
} as const;

export const MERMAID_WIDTH_FIXTURE_SOURCE = "flowchart LR\n  W --> X";
export const MERMAID_WIDTH_FIXTURE_UI_KEY = mermaidUiKey(
  MERMAID_WIDTH_FIXTURE_SOURCE,
  0,
);
export const MERMAID_STREAM_FIXTURE_UI_KEY = mermaidOpenKey("stream:live", 0);
export const MERMAID_STREAM_FIXTURE_SOURCE = [
  "flowchart LR",
  "  A[开始] --> B[处理]",
  "  B --> C[完成]",
].join("\n");
const FIXTURE_THREAD = "th_mermaid_width";
const BASE_TIME = 1_700_000_000_000;
const VIEWPORT_COLS = [120, 100, 80] as const;
let viewportStep = 0;
let streamStep = 0;
function envelope(seq: number, payload: FactEnvelope["payload"]): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: FIXTURE_THREAD,
    thread_seq: seq,
    fact_id: `fact_mermaid_fixture_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_mermaid_fixture",
    created_at_ms: BASE_TIME,
    payload,
  };
}

const store = createAppStore(new MemoryMockTransport());
store.thread.update((current) => ({ ...current, thread_id: FIXTURE_THREAD }));
store.applyFact(
  envelope(1, {
    kind: "user_input_accepted",
    content: { storage: "inline", text: "请画出宽度图" },
    source: "ui",
  }),
);
store.applyFact(
  envelope(2, {
    kind: "llm_call_committed",
    step_index: 0,
    epoch_id: "ep_mermaid",
    model_id: "claude-sonnet-4",
    assistant_text: {
      storage: "inline",
      text: [
        "图前说明",
        "",
        "```mermaid",
        MERMAID_WIDTH_FIXTURE_SOURCE,
        "```",
        "",
        "图后说明",
      ].join("\n"),
    },
  }),
);
store.applyDelta({
  kind: "assistant_text_delta",
  thread_id: FIXTURE_THREAD,
  correlation_id: "corr_mermaid_fixture",
  step_index: 1,
  delta: ["```mermaid", MERMAID_STREAM_FIXTURE_SOURCE].join("\n"),
});
store.dispatchNav({ type: "OPEN_THREAD" });

function resizeViewport() {
  viewportStep = (viewportStep + 1) % VIEWPORT_COLS.length;
  store.dispatchNav({
    type: "RESIZE",
    viewportClass: "wide",
    cols: VIEWPORT_COLS[viewportStep],
  });
}

const STREAM_STEPS = ["\n  C --> D[收尾]", "\n  D --> E[汇总]", "\n  E --> F[结束]"];

function appendStreamStep() {
  const chunk = STREAM_STEPS[streamStep % STREAM_STEPS.length];
  streamStep += 1;
  store.applyDelta({
    kind: "assistant_text_delta",
    thread_id: FIXTURE_THREAD,
    correlation_id: "corr_mermaid_fixture",
    step_index: 1,
    delta: chunk,
  });
}

function closeStreamFence() {
  store.applyDelta({
    kind: "assistant_text_delta",
    thread_id: FIXTURE_THREAD,
    correlation_id: "corr_mermaid_fixture",
    step_index: 1,
    delta: "\n```",
  });
}

function toggleFixtureTheme() {
  const next = colorScheme() === "dark" ? "light" : "dark";
  store.setThemeMode(next);
}

mount(() => (
  <View testID={MERMAID_WIDTH_FIXTURE_IDS.root} class="flex-1 bg-background">
    <View class="flex-row items-center gap-2 p-1">
      <Button
        testID={MERMAID_WIDTH_FIXTURE_IDS.resize}
        label="调整列宽"
        variant="secondary"
        size="sm"
        onPress={resizeViewport}
      />
      <Button
        testID={MERMAID_WIDTH_FIXTURE_IDS.release}
        label="追加流式"
        variant="secondary"
        size="sm"
        onPress={appendStreamStep}
      />
      <Button
        testID={MERMAID_WIDTH_FIXTURE_IDS.close}
        label="闭合围栏"
        variant="secondary"
        size="sm"
        onPress={closeStreamFence}
      />
      <Button
        testID={MERMAID_WIDTH_FIXTURE_IDS.theme}
        label="切换主题"
        variant="secondary"
        size="sm"
        onPress={toggleFixtureTheme}
      />
      <Text
        testID={MERMAID_WIDTH_FIXTURE_IDS.calls}
        class="select-none text-xs text-muted-foreground"
      >
        {`blocks:${Object.keys(store.mermaidBlocks()).length} latest:${Object.keys(store.mermaidLatestReady()).length}`}
      </Text>
      <Text
        testID={MERMAID_WIDTH_FIXTURE_IDS.platform}
        class="select-none text-xs text-muted-foreground"
      >
        {`${platform.idiom} scheme:${colorScheme()}`}
      </Text>
      <Text
        testID={MERMAID_WIDTH_FIXTURE_IDS.themeVars}
        class="select-none text-xs text-muted-foreground"
      >
        {peleThemeVars()}
      </Text>
    </View>
    <Transcript store={store} />
  </View>
));
