// ~keep
// 交互回归夹具：在真实 App 壳内预置长工具输出、已提交思考、Surface 长参数与恢复态事实，验证 Ctrl+O 与降级文案。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { AttachThreadResponse, FactEnvelope, FactPayload } from "../../protocol";

const THREAD = "th_local_1";
const BASE_TIME = 1_700_000_000_000;

class AppToolTransport extends MemoryMockTransport {
  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    return { ...base, active_epoch: null, pending_decisions: [] };
  }
}

const store = createAppStore(new AppToolTransport());
store.thread.update((current) => ({ ...current, thread_id: THREAD }));

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: THREAD,
    thread_seq: seq,
    fact_id: `fact_app_tool_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_app_tool",
    idempotency_key: null,
    created_at_ms: BASE_TIME + seq * 1000,
    payload,
  };
}

store.applyFact(
  envelope(1, {
    kind: "user_input_accepted",
    content: { storage: "inline", text: "检查长输出与恢复态" },
    source: "tui",
  }),
);
store.applyFact(
  envelope(2, {
    kind: "llm_call_committed",
    step_index: 0,
    epoch_id: "ep_app_tool",
    model_id: "neutral",
    assistant_text: { storage: "inline", text: "先执行检查" },
    reasoning: { storage: "inline", text: "已提交推理不应实时悬挂" },
    finish_reason: { reason: "tool_use" },
  }),
);
store.applyFact(
  envelope(3, {
    kind: "tool_call_planned",
    step_index: 1,
    tool_call_id: "tc_long",
    wire_name: "bash",
    side_effect: "external_side_effect",
    arguments: { storage: "inline", text: JSON.stringify({ command: "seq 1 5" }) },
  }),
);
store.applyFact(
  envelope(4, {
    kind: "tool_call_completed",
    tool_call_id: "tc_long",
    wire_name: "bash",
    is_error: false,
    output: { storage: "inline", text: "1\n2\n3\n4\n5\n" },
    exit_code: 0,
    duration_ms: 23,
  }),
);
store.applyFact(
  envelope(5, {
    kind: "tool_call_planned",
    tool_call_id: "tc_surface",
    wire_name: "surface",
    arguments: {
      storage: "inline",
      text: JSON.stringify({
        action: "present",
        schema_version: 1,
        title: "巡检测试超长参数尾标",
        blocks: [{ type: "markdown", text: "参数可见性检查" }],
      }),
    },
  }),
);
store.applyFact(
  envelope(6, {
    kind: "tool_call_indeterminate",
    tool_call_id: "tc_unknown",
    original_planned_fact_id: "fact_planned_unknown",
    inspect_summary: "exec driver inspect returned Unknown",
  }),
);
store.dispatchNav({ type: "OPEN_THREAD" });

export const APP_TOOL_FIXTURE_IDS = {
  root: "app-tool-fixture",
} as const;

mount(() => (
  <View testID={APP_TOOL_FIXTURE_IDS.root} class="flex-1">
    <App store={store} />
  </View>
));
