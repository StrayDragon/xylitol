// ~keep
// 执行行边界夹具：覆盖大 CAS 尾读展示不再被初始预览反向截断，以及 run_code 返回值接入 200 行上限。

import { mount, View } from "nsh";
import type {
  FactEnvelope,
  FactPayload,
  ReadCasBlobResponse,
} from "../../../protocol";
import { createAppStore } from "../../../store";
import { MemoryMockTransport } from "../../../transport";
import { ExecAndCodeModeRow } from "../ExecAndCodeModeRow";

export const EXEC_BOUNDS_FIXTURE_IDS = {
  root: "exec-bounds-fixture",
} as const;

const THREAD = "th_exec_bounds";
const BASE_TIME = 1_700_000_000_000;
const BIG_CAS_BLAKE3 = "d".repeat(64);
const BIG_CAS_TEXT = `${"x".repeat(70 * 1024)}TAIL_BOUNDS_MARKER`;

function envelope(seq: number, payload: FactPayload): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: THREAD,
    thread_seq: seq,
    fact_id: `fact_exec_bounds_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_exec_bounds",
    created_at_ms: BASE_TIME + seq,
    payload,
  };
}

class ExecBoundsTransport extends MemoryMockTransport {
  async readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
    tailBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    if (blake3 === BIG_CAS_BLAKE3) {
      const cap = Math.max(1, maxBytes ?? 65_536);
      const byteLen = BIG_CAS_TEXT.length;
      const effectiveOffset =
        typeof tailBytes === "number" && tailBytes > 0
          ? Math.max(0, byteLen - Math.min(tailBytes, cap))
          : (offset ?? 0);
      return {
        blake3,
        content: BIG_CAS_TEXT.slice(effectiveOffset, effectiveOffset + cap),
        is_utf8: true,
        byte_len: byteLen,
        offset: effectiveOffset,
        truncated: effectiveOffset + cap < byteLen,
      };
    }
    return super.readCasBlob(blake3, offset, maxBytes, tailBytes);
  }
}

const runCodeLines = Array.from({ length: 500 }, (_, index) => `rc-line-${index}`).join("\n");

const store = createAppStore(new ExecBoundsTransport());
store.thread.update((current) => ({ ...current, thread_id: THREAD }));
store.applyFact(
  envelope(1, {
    kind: "tool_call_planned",
    tool_call_id: "tc_cas_bounds",
    wire_name: "bash",
    arguments: { storage: "inline", text: JSON.stringify({ command: "big output" }) },
  }),
);
store.applyFact(
  envelope(2, {
    kind: "tool_call_completed",
    tool_call_id: "tc_cas_bounds",
    wire_name: "bash",
    is_error: true,
    output: {
      storage: "cas",
      blake3: BIG_CAS_BLAKE3,
      byte_len: BIG_CAS_TEXT.length,
      preview: "xxxx",
      content_type: "text/plain",
      truncated: true,
    },
    exit_code: 1,
  }),
);
store.applyFact(
  envelope(3, {
    kind: "tool_call_planned",
    tool_call_id: "tc_rc_bounds",
    wire_name: "run_code",
    arguments: { storage: "inline", text: JSON.stringify({ code: "return lines;" }) },
  }),
);
store.applyFact(
  envelope(4, {
    kind: "tool_call_completed",
    tool_call_id: "tc_rc_bounds",
    wire_name: "run_code",
    is_error: false,
    output: { storage: "inline", text: runCodeLines },
    duration_ms: 12,
  }),
);

function itemFor(toolCallId: string) {
  return () => {
    const item = store.transcript().find((row) => row.toolCallId === toolCallId);
    if (!item) throw new Error(`fixture tool missing: ${toolCallId}`);
    return item;
  };
}

mount(() => (
  <View testID={EXEC_BOUNDS_FIXTURE_IDS.root} class="flex-1 bg-background">
    <ExecAndCodeModeRow store={store} item={itemFor("tc_cas_bounds")} />
    <ExecAndCodeModeRow store={store} item={itemFor("tc_rc_bounds")} />
  </View>
));
