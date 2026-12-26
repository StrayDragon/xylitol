// ~keep
// 测试夹具：提交一轮输入即灌入双 Turn 轨迹、debug.llm_trace 载荷引用与可 CAS 分页的 JSON 内容。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type {
  CasRef,
  FactPayload,
  ReadCasBlobResponse,
} from "../../protocol";

function utf8ByteLength(value: string): number {
  let bytes = 0;
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && index + 1 < value.length) {
      const next = value.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        index += 1;
      } else {
        bytes += 3;
      }
    } else bytes += 3;
  }
  return bytes;
}

const SMALL_JSON = JSON.stringify({
  model: "claude-sonnet-4",
  reasoning: { effort: "high" },
  messages: [{ role: "user", content: "hello mermaid" }],
});
const LARGE_JSON = JSON.stringify({
  model: "gpt-4.1",
  reasoning: { effort: "low" },
  payload: "x".repeat(70_000),
  tail: "LARGE_TAIL_MARKER",
});

const SMALL_REF: CasRef = {
  blake3: "cas_wire_small",
  byte_len: utf8ByteLength(SMALL_JSON),
  preview: SMALL_JSON.slice(0, 32),
  content_type: "application/json",
  truncated: false,
};
const LARGE_REF: CasRef = {
  blake3: "cas_request_large",
  byte_len: utf8ByteLength(LARGE_JSON),
  preview: LARGE_JSON.slice(0, 32),
  content_type: "application/json",
  truncated: true,
};

const BLOBS: Readonly<Record<string, string>> = Object.freeze({
  [SMALL_REF.blake3]: SMALL_JSON,
  [LARGE_REF.blake3]: LARGE_JSON,
});

class InspectTransport extends MemoryMockTransport {
  private factSeq = 2000;

  private emitFactWithId(factId: string, payload: FactPayload): void {
    this.factSeq += 1;
    this.emitFact({
      global_seq: this.factSeq,
      thread_id: "th_local_1",
      thread_seq: this.factSeq,
      fact_id: factId,
      fact_type: "fixture.inspect",
      schema_version: 1,
      correlation_id: "corr_inspect",
      created_at_ms: 1_700_000_000_000 + this.factSeq,
      payload,
    });
  }

  async submitInput(
    _threadId: string,
    content: string,
    _idempotencyKey: string,
    attachments: CasRef[] = [],
  ): Promise<void> {
    this.emitFactWithId("fact_user_1", {
      kind: "user_input_accepted",
      content: { storage: "inline", text: content },
      attachments,
      source: "tui",
    });

    this.emitFactWithId("fact_turn_1_started", { kind: "turn_started" });
    this.emitFactWithId("fact_step_1_started", {
      kind: "step_started",
      step_index: 0,
      epoch_id: "ep_trace",
    });
    this.emitFactWithId("fact_llm_1", {
      kind: "llm_call_committed",
      step_index: 0,
      epoch_id: "ep_trace",
      assistant_text: { storage: "inline", text: "第一条回复" },
      model_id: "claude-sonnet-4",
      usage: {
        input_tokens: 1200,
        output_tokens: 300,
        cache_read_tokens: 900,
        cache_write_tokens: 0,
        cost_micros: 40000,
      },
      finish_reason: { reason: "tool_use" },
    });
    this.emitFactWithId("fact_tool_1_planned", {
      kind: "tool_call_planned",
      step_index: 0,
      tool_call_id: "tc_edit_1",
      wire_name: "edit",
      side_effect: "project_write",
      arguments: {
        storage: "inline",
        text: '{"path":"crates/xylitol-cli/src/bridge.rs","old":"AsciiWidth::Default","new":"TerminalWidthProfile::Cjk"}',
      },
    });
    this.emitFactWithId("fact_tool_1_completed", {
      kind: "tool_call_completed",
      tool_call_id: "tc_edit_1",
      wire_name: "edit",
      is_error: false,
      output: {
        storage: "inline",
        text: "crates/xylitol-cli/src/bridge.rs 已更新",
      },
      duration_ms: 120,
    });
    this.emitFactWithId("fact_trace_1", {
      kind: "extension_fact",
      namespace: "debug.llm_trace",
      ext_type: "call",
      cas_refs: [],
      data: {
        epoch_id: "ep_trace",
        step_index: 0,
        attempt: 1,
        model_id: "claude-sonnet-4",
        provider_id: "anthropic",
        duration_ms: 1800,
        ok: true,
        finish_reason: "tool_use",
        usage: {
          input_tokens: 1200,
          output_tokens: 300,
          cache_read_tokens: 900,
          cache_write_tokens: 0,
          cost_micros: 40000,
        },
        prefix_digest: "4b7e1102",
        request_cas: null,
        wire_request_cas: SMALL_REF,
      },
    });
    this.emitFactWithId("fact_step_1_completed", {
      kind: "step_completed",
      step_index: 0,
      has_more_work: false,
    });
    this.emitFactWithId("fact_turn_1_completed", {
      kind: "turn_completed",
      total_steps: 1,
    });

    this.emitFactWithId("fact_turn_2_started", { kind: "turn_started" });
    this.emitFactWithId("fact_step_2_started", {
      kind: "step_started",
      step_index: 0,
      epoch_id: "ep_trace",
    });
    this.emitFactWithId("fact_llm_2", {
      kind: "llm_call_committed",
      step_index: 0,
      epoch_id: "ep_trace",
      assistant_text: { storage: "inline", text: "第二条回复" },
      model_id: "gpt-4.1",
      usage: {
        input_tokens: 800,
        output_tokens: 200,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        cost_micros: 70000,
      },
      finish_reason: { reason: "stop" },
    });
    this.emitFactWithId("fact_tool_2_planned", {
      kind: "tool_call_planned",
      step_index: 0,
      tool_call_id: "tc_bash_2",
      wire_name: "bash",
      side_effect: "read_only",
      arguments: { storage: "inline", text: '{"command":"cargo test"}' },
    });
    this.emitFactWithId("fact_tool_2_completed", {
      kind: "tool_call_completed",
      tool_call_id: "tc_bash_2",
      wire_name: "bash",
      is_error: false,
      output: { storage: "inline", text: "ok: 0 warnings" },
      duration_ms: 240,
    });
    this.emitFactWithId("fact_trace_2", {
      kind: "extension_fact",
      namespace: "debug.llm_trace",
      ext_type: "call",
      cas_refs: [],
      data: {
        epoch_id: "ep_trace",
        step_index: 0,
        attempt: 1,
        model_id: "gpt-4.1",
        provider_id: "openai",
        duration_ms: 1340,
        ok: true,
        finish_reason: "stop",
        usage: {
          input_tokens: 800,
          output_tokens: 200,
          cache_read_tokens: 0,
          cache_write_tokens: 0,
          cost_micros: 70000,
        },
        prefix_digest: "91cd00fa",
        request_cas: LARGE_REF,
        wire_request_cas: null,
      },
    });
    this.emitFactWithId("fact_step_2_completed", {
      kind: "step_completed",
      step_index: 0,
      has_more_work: false,
    });
    this.emitFactWithId("fact_turn_2_completed", {
      kind: "turn_completed",
      total_steps: 1,
    });
  }

  async readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
  ): Promise<ReadCasBlobResponse> {
    const blob = BLOBS[blake3] ?? "";
    const byteLen = utf8ByteLength(blob);
    const start = offset ?? 0;
    const cap = Math.max(1, maxBytes ?? 65_536);
    const content = blob.slice(start, start + cap);
    return {
      blake3,
      content,
      is_utf8: true,
      byte_len: byteLen,
      offset: start,
      truncated: start + content.length < byteLen,
    };
  }
}

export const INSPECT_FIXTURE_IDS = {
  root: "inspect-fixture",
} as const;

export function InspectFixture() {
  const store = createAppStore(new InspectTransport());
  return (
    <View testID={INSPECT_FIXTURE_IDS.root} class="flex-1">
      <App store={store} />
    </View>
  );
}

mount(InspectFixture);
