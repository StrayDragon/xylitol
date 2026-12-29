// ~keep
// 静态大输出渲染夹具：完成态工具携带 >10 万行 inline 文本，验证静态分支预览上限。

import { mount, View } from "nsh";
import type { FactEnvelope, FactPayload } from "../../../protocol";
import { createAppStore } from "../../../store";
import { MemoryMockTransport } from "../../../transport";
import { ExecAndCodeModeRow } from "../ExecAndCodeModeRow";

export const LARGE_STATIC_OUTPUT_FIXTURE_IDS = {
  root: "large-static-output-fixture",
} as const;

const THREAD = "th_local_1";
const BASE_TIME = 1_700_000_000_000;

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: THREAD,
    thread_seq: seq,
    fact_id: `fact_large_static_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_large_static",
    created_at_ms: BASE_TIME + seq,
    payload,
  };
}

let staticText = "";
for (let index = 0; index < 101_000; index += 1) {
  staticText += `static-${index}\n`;
}

const store = createAppStore(new MemoryMockTransport());
store.thread.update((current) => ({ ...current, thread_id: THREAD }));
store.applyFact(
  envelope(1, {
    kind: "tool_call_planned",
    tool_call_id: "tc_static",
    wire_name: "bash",
    arguments: { storage: "inline", text: JSON.stringify({ command: "seq 1 101000" }) },
  }),
);
store.applyFact(
  envelope(2, {
    kind: "tool_call_completed",
    tool_call_id: "tc_static",
    wire_name: "bash",
    is_error: false,
    output: { storage: "inline", text: staticText },
    exit_code: 0,
  }),
);

mount(() => (
  <View testID={LARGE_STATIC_OUTPUT_FIXTURE_IDS.root} class="flex-1 bg-background">
    <ExecAndCodeModeRow
      store={store}
      item={() => {
        const item = store.transcript().find((row) => row.toolCallId === "tc_static");
        if (!item) throw new Error("fixture tool missing: tc_static");
        return item;
      }}
    />
  </View>
));
