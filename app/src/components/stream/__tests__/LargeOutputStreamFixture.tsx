// ~keep
// 大输出渲染回归夹具：注入 >10 万行工具输出，验证流式 chunk 与静态输出两分支都受预览上限约束。

import { mount, View } from "nsh";
import type { FactEnvelope, FactPayload } from "../../../protocol";
import { createAppStore } from "../../../store";
import { MemoryMockTransport } from "../../../transport";
import { ExecAndCodeModeRow } from "../ExecAndCodeModeRow";

export const LARGE_OUTPUT_FIXTURE_IDS = {
  root: "large-output-fixture",
} as const;

const THREAD = "th_local_1";
const BASE_TIME = 1_700_000_000_000;

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: THREAD,
    thread_seq: seq,
    fact_id: `fact_large_output_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_large_output",
    created_at_ms: BASE_TIME + seq,
    payload,
  };
}

const store = createAppStore(new MemoryMockTransport());
store.thread.update((current) => ({ ...current, thread_id: THREAD }));

store.applyFact(
  envelope(1, {
    kind: "tool_call_planned",
    tool_call_id: "tc_large",
    wire_name: "bash",
    arguments: { storage: "inline", text: JSON.stringify({ command: "seq 1 101000" }) },
  }),
);
for (let batch = 0; batch < 1000; batch += 1) {
  let chunk = "";
  for (let line = 0; line < 101; line += 1) {
    chunk += `chunk-${batch * 101 + line}\n`;
  }
  store.applyDelta({
    kind: "tool_output_chunk",
    thread_id: THREAD,
    tool_call_id: "tc_large",
    stream: "stdout",
    chunk,
  });
}

function itemFor(toolCallId: string) {
  return () => {
    const item = store.transcript().find((row) => row.toolCallId === toolCallId);
    if (!item) throw new Error(`fixture tool missing: ${toolCallId}`);
    return item;
  };
}

mount(() => (
  <View testID={LARGE_OUTPUT_FIXTURE_IDS.root} class="flex-1 bg-background">
    <ExecAndCodeModeRow store={store} item={itemFor("tc_large")} />
  </View>
));
