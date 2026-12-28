// ~keep
// Mermaid 宽度与缓存夹具：可控挂起渲染，验证流式/渲染中稳定折叠、旧图保留、宽度重算与 GUI SVG 免重算。

import { mount, platform, signal, Text, View } from "nsh";
import { mermaidUiKey } from "../../../mermaidDocument";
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
} as const;

export const MERMAID_WIDTH_FIXTURE_SOURCE = "flowchart LR\n  W --> X";
export const MERMAID_WIDTH_FIXTURE_UI_KEY = mermaidUiKey(
  MERMAID_WIDTH_FIXTURE_SOURCE,
  0,
);

const FIXTURE_THREAD = "th_mermaid_width";
const BASE_TIME = 1_700_000_000_000;
const VIEWPORT_COLS = [120, 100, 80] as const;
const callCount = signal(0);
const doneCount = signal(0);
let viewportStep = 0;
const pendingReleases: Array<() => void> = [];

function releasePending() {
  for (const release of pendingReleases.splice(0)) release();
}

class ControlledMermaidTransport extends MemoryMockTransport {
  async renderMermaid(
    source: string,
    width: number,
  ): Promise<{ lines: string[] | null; svg?: string | null } | null> {
    if (source.includes("FAIL")) return null;
    callCount.update((count) => count + 1);
    const result = {
      lines: ["[W]──▶X", `列宽 ${width}`],
      svg: `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="240"></svg>`,
    };
    await new Promise<void>((resolve) => {
      pendingReleases.push(resolve);
    });
    doneCount.update((count) => count + 1);
    return result;
  }
}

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

const store = createAppStore(new ControlledMermaidTransport());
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
store.dispatchNav({ type: "OPEN_THREAD" });

function resizeViewport() {
  viewportStep = (viewportStep + 1) % VIEWPORT_COLS.length;
  store.dispatchNav({
    type: "RESIZE",
    viewportClass: "wide",
    cols: VIEWPORT_COLS[viewportStep],
  });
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
        label="释放渲染"
        variant="secondary"
        size="sm"
        onPress={releasePending}
      />
      <Text
        testID={MERMAID_WIDTH_FIXTURE_IDS.calls}
        class="select-none text-xs text-muted-foreground"
      >
        {`calls:${callCount()} done:${doneCount()}`}
      </Text>
      <Text
        testID={MERMAID_WIDTH_FIXTURE_IDS.platform}
        class="select-none text-xs text-muted-foreground"
      >
        {platform.idiom}
      </Text>
    </View>
    <Transcript store={store} />
  </View>
));
