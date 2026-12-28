// ~keep
// 流模块与 TopTabs 的测试夹具入口：注入确定性 Fact/Delta，统一挂载真实 Transcript 与 S3 TopTabs。

import { mount, View } from "nsh";
import type {
  CasRef,
  FactEnvelope,
  FactPayload,
  ReadCasBlobResponse,
} from "../../../protocol";
import { createAppStore } from "../../../store";
import { MemoryMockTransport } from "../../../transport";
import { TopTabs } from "../../TopTabs";
import { Transcript } from "../../Transcript";

export const STREAM_FIXTURE_IDS = {
  root: "stream-fixture",
} as const;

const FIXTURE_THREAD = "th_fixture";
const BASE_TIME = 1_700_000_000_000;
const IMAGE_SRC = `data:image/svg+xml;utf8,${encodeURIComponent(
  "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8'/></svg>",
)}`;
const BIG_CAS_BLAKE3 = "c".repeat(64);
const BIG_CAS_TEXT = `${"x".repeat(70 * 1024)}TAIL_MARKER`;

function attachment(
  blake3: string,
  contentType: string,
  byteLen: number,
  preview = "",
): CasRef {
  return {
    blake3,
    byte_len: byteLen,
    preview,
    content_type: contentType,
    truncated: false,
  };
}

function envelope(
  seq: number,
  payload: FactPayload,
  createdAtMs = BASE_TIME,
): FactEnvelope {
  return {
    global_seq: seq,
    thread_id: FIXTURE_THREAD,
    thread_seq: seq,
    fact_id: `fact_fixture_${seq}`,
    fact_type: "fixture",
    schema_version: 1,
    correlation_id: "corr_fixture",
    created_at_ms: createdAtMs,
    payload,
  };
}

class StreamFixtureTransport extends MemoryMockTransport {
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

  async renderMermaid(
    source: string,
    width: number,
  ): Promise<{ lines: string[] | null; svg?: string | null } | null> {
    if (source.includes("FAIL")) return null;
    return {
      lines: ["[A]──▶[B]"],
      svg: `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="240"></svg>`,
    };
  }
}

function seedStream(store: ReturnType<typeof createAppStore>) {
  store.applyFact(
    envelope(1, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "按这张架构草图和日志，把 DiffView 的 split 对齐修掉" },
      source: "steer",
      attachments: [
        attachment("a".repeat(64), "image/png", 184 * 1024, IMAGE_SRC),
        attachment("b".repeat(64), "application/pdf", 420 * 1024),
        attachment("d".repeat(64), "audio/mp4", 18 * 1024),
        attachment("e".repeat(64), "video/mp4", 1_400 * 1024),
      ],
    }),
  );
  store.applyFact(
    envelope(2, {
      kind: "user_input_accepted",
      content: {
        storage: "inline",
        text: Array.from({ length: 12 }, (_, index) => `第 ${index + 1} 行粘贴内容`).join("\n"),
      },
      source: "ui",
    }),
  );
  store.applyDelta({
    kind: "reasoning_delta",
    thread_id: FIXTURE_THREAD,
    correlation_id: "corr_fixture",
    step_index: 0,
    delta: "先分析 bridge 宽度边界",
  });
  store.applyFact(
    envelope(
      3,
      {
        kind: "llm_call_committed",
        step_index: 0,
        epoch_id: "ep_1",
        model_id: "claude-sonnet-4",
        assistant_text: {
          storage: "inline",
          text:
            "渲染结论如下\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n中间正文\n\n```mermaid\nFAIL\n```\n\n其余正文",
        },
        reasoning: { storage: "inline", text: "检查宽度与回退策略" },
        finish_reason: { reason: "length" },
      },
      Date.now() + 3200,
    ),
  );
  store.applyFact(
    envelope(4, {
      kind: "tool_call_planned",
      step_index: 1,
      tool_call_id: "tc_read",
      wire_name: "read",
      side_effect: "read_only",
      arguments: { storage: "inline", text: '{"path":"crates/xylitol-cli/src/bridge.rs"}' },
    }),
  );
  store.applyFact(
    envelope(5, {
      kind: "tool_call_completed",
      tool_call_id: "tc_read",
      wire_name: "read",
      is_error: false,
      output: { storage: "inline", text: "fn main() {}" },
      duration_ms: 12,
    }),
  );
  store.applyFact(
    envelope(6, {
      kind: "tool_call_planned",
      tool_call_id: "tc_glob",
      wire_name: "glob",
      side_effect: "read_only",
      arguments: { storage: "inline", text: '{"pattern":"crates/xylitol-cli/src/**/*.rs"}' },
    }),
  );
  store.applyFact(
    envelope(7, {
      kind: "tool_call_completed",
      tool_call_id: "tc_glob",
      wire_name: "glob",
      is_error: false,
      output: { storage: "inline", text: "bridge.rs\nmain.rs" },
      duration_ms: 8,
    }),
  );
  store.applyFact(
    envelope(8, {
      kind: "tool_call_planned",
      tool_call_id: "tc_grep",
      wire_name: "grep",
      side_effect: "read_only",
      arguments: { storage: "inline", text: '{"pattern":"mermaid"}' },
    }),
  );
  store.applyFact(
    envelope(9, {
      kind: "tool_call_completed",
      tool_call_id: "tc_grep",
      wire_name: "grep",
      is_error: false,
      output: { storage: "inline", text: "bridge.rs:42" },
      duration_ms: 28,
    }),
  );

  store.applyFact(
    envelope(10, {
      kind: "tool_call_planned",
      tool_call_id: "tc_mcp",
      wire_name: "mcp:context7.query_docs",
      side_effect: "external_side_effect",
      arguments: { storage: "inline", text: '{"query":"merman ascii options"}' },
    }),
  );
  store.applyFact(
    envelope(11, {
      kind: "tool_call_completed",
      tool_call_id: "tc_mcp",
      wire_name: "mcp:context7.query_docs",
      is_error: false,
      output: { storage: "inline", text: "3 条文档片段" },
      duration_ms: 610,
    }),
  );

  store.applyFact(
    envelope(12, {
      kind: "tool_call_planned",
      tool_call_id: "tc_edit",
      wire_name: "edit",
      side_effect: "project_write",
      arguments: {
        storage: "inline",
        text: JSON.stringify({
          path: "crates/xylitol-cli/src/bridge.rs",
          old_string: "let width = 80;",
          new_string: "let width = 120;",
        }),
      },
    }),
  );
  store.applyFact(
    envelope(13, {
      kind: "tool_call_completed",
      tool_call_id: "tc_edit",
      wire_name: "edit",
      is_error: false,
      output: { storage: "inline", text: "已更新" },
      duration_ms: 9,
    }),
  );

  store.applyFact(
    envelope(14, {
      kind: "tool_call_planned",
      tool_call_id: "tc_write",
      wire_name: "write",
      side_effect: "project_write",
      arguments: {
        storage: "inline",
        text: JSON.stringify({
          path: "app/src/ui/ToastOverlay.tsx",
          content: "第一行\n第二行\n第三行",
        }),
      },
    }),
  );
  store.applyFact(
    envelope(15, {
      kind: "tool_call_completed",
      tool_call_id: "tc_write",
      wire_name: "write",
      is_error: false,
      output: { storage: "inline", text: "新建文件" },
      duration_ms: 6,
    }),
  );

  store.applyFact(
    envelope(16, {
      kind: "tool_call_planned",
      tool_call_id: "tc_bash",
      wire_name: "bash",
      side_effect: "external_side_effect",
      arguments: { storage: "inline", text: JSON.stringify({ command: "just app-test" }) },
    }),
  );
  store.applyDelta({
    kind: "tool_output_chunk",
    thread_id: FIXTURE_THREAD,
    tool_call_id: "tc_bash",
    stream: "stdout",
    chunk: "ok\n",
  });
  store.applyDelta({
    kind: "tool_output_chunk",
    thread_id: FIXTURE_THREAD,
    tool_call_id: "tc_bash",
    stream: "stderr",
    chunk: "warn\n",
  });
  store.applyFact(
    envelope(17, {
      kind: "tool_call_completed",
      tool_call_id: "tc_bash",
      wire_name: "bash",
      is_error: true,
      output: { storage: "inline", text: "ok\nwarn\n" },
      exit_code: 1,
      duration_ms: 42,
    }),
  );

  store.applyFact(
    envelope(18, {
      kind: "tool_call_planned",
      tool_call_id: "tc_abort",
      wire_name: "bash",
      side_effect: "external_side_effect",
      arguments: { storage: "inline", text: JSON.stringify({ command: "cargo test --workspace" }) },
    }),
  );
  store.applyFact(
    envelope(19, {
      kind: "tool_call_aborted",
      tool_call_id: "tc_abort",
      wire_name: "bash",
      reason: "timeout",
      partial_output: { storage: "inline", text: "partial output" },
      duration_ms: 30_000,
    }),
  );

  store.applyFact(
    envelope(20, {
      kind: "tool_call_indeterminate",
      tool_call_id: "tc_unknown",
      original_planned_fact_id: "fact_planned",
      inspect_summary: "崩溃恢复状态待人工确认",
    }),
  );

  store.applyFact(
    envelope(21, {
      kind: "tool_call_planned",
      tool_call_id: "tc_rc",
      wire_name: "run_code",
      side_effect: "external_side_effect",
      arguments: {
        storage: "inline",
        text: JSON.stringify({ code: "const x = 1;\nreturn x;" }),
      },
    }),
  );
  store.applyFact(
    envelope(22, {
      kind: "tool_call_completed",
      tool_call_id: "tc_rc",
      wire_name: "run_code",
      is_error: false,
      output: { storage: "inline", text: "return: 1" },
      duration_ms: 145,
    }),
  );
  store.applyFact(
    envelope(23, {
      kind: "extension_fact",
      namespace: "codemode",
      ext_type: "execution_audit",
      data: {
        entries: [
          { call_index: 1, wire_name: "grep", ok: true, duration_ms: 24, pattern: "mermaid" },
          { call_index: 2, wire_name: "read", ok: true, duration_ms: 11, path: "bridge.rs" },
        ],
      },
    }),
  );

  store.applyFact(
    envelope(24, {
      kind: "tool_call_planned",
      tool_call_id: "tc_cas",
      wire_name: "bash",
      side_effect: "external_side_effect",
      arguments: {
        storage: "inline",
        text: JSON.stringify({ command: "cargo test -p xylitol-cli" }),
      },
    }),
  );
  store.applyFact(
    envelope(25, {
      kind: "tool_call_completed",
      tool_call_id: "tc_cas",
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
      exit_code: 101,
      duration_ms: 4200,
    }),
  );

  store.applyFact(
    envelope(26, {
      kind: "project_rewound",
      from_checkpoint_id: "cp_3",
      to_checkpoint_id: "cp_4",
      scope: { mode: "full_project" },
      invalidated_verification_ids: ["ver_1"],
      diff_summary: {},
    }),
  );
  store.applyFact(
    envelope(27, {
      kind: "context_epoch_compacted",
      closed_epoch_id: "ep_1",
      end_seq: 26,
      strategy: "manual",
      tokens_before: 84_000,
      tokens_after: 18_000,
    }),
  );
  store.applyFact(
    envelope(28, {
      kind: "context_epoch_opened",
      epoch_id: "ep_2",
      epoch_index: 2,
      model_id: "claude-sonnet-4",
      start_seq: 28,
      open_reason: "compacted",
      rollup: {
        goal: "完成流式展示层",
        progress: [{ id: "p1", summary: "补齐流模块", status: "done" }],
        decisions: [
          {
            id: "d1",
            title: "DiffView 固定 classic",
            rationale: "TUI 下 bars 不可见",
          },
        ],
        verifications: [
          {
            id: "v1",
            command_or_source: "just app-test",
            summary: "app-check 通过",
            status: { state: "valid" },
          },
        ],
        open_questions: ["窄屏 64 列如何处理?"],
      },
    }),
  );
  store.applyFact(
    envelope(29, {
      kind: "decision_resolved",
      decision_token: "dec_ok",
      outcome: { status: "approved" },
      actor: "web:c2",
    }),
  );
  store.applyFact(
    envelope(30, {
      kind: "turn_completed",
      total_steps: 3,
    }),
  );
  store.applyFact(
    envelope(31, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "继续" },
      source: "ui",
    }),
  );
  store.applyFact(
    envelope(32, {
      kind: "turn_cancelled",
      reason: "user_cancelled",
    }),
  );
  store.applyFact(
    envelope(33, {
      kind: "turn_cancelled",
      reason: "provider_fatal: HTTP 502",
    }),
  );
  store.applyDelta({
    kind: "task_heartbeat",
    thread_id: FIXTURE_THREAD,
    correlation_id: "corr_fixture",
    phase: "tool",
    elapsed_ms: 2500,
  });
  store.applyFact(
    envelope(34, {
      kind: "context_epoch_opened",
      epoch_id: "ep_empty",
      epoch_index: 3,
      model_id: "neutral",
      start_seq: 34,
      open_reason: "idle_cache_refresh",
      rollup: {
        goal: "",
        progress: [],
        decisions: [],
        verifications: [],
        open_questions: [],
      },
    }),
  );
  // ~keep 同一消息含已闭合与未闭合 Mermaid：前者原位渲染，后者保持单行生成中且不阻塞前图。
  store.applyFact(
    envelope(35, {
      kind: "llm_call_committed",
      step_index: 2,
      epoch_id: "ep_empty",
      model_id: "claude-sonnet-4",
      assistant_text: {
        storage: "inline",
        text: [
          "待补架构图",
          "",
          "```mermaid",
          "flowchart LR",
          "  R --> S",
          "```",
          "",
          "```mermaid",
          "flowchart TD",
          "  P --> Q",
        ].join("\n"),
      },
    }),
  );
  store.applyFact(
    envelope(36, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "插件注入的外部消息" },
      source: "plugin:observer",
    }),
  );
  store.applyFact(
    envelope(
      37,
      {
        kind: "user_input_accepted",
        content: { storage: "inline", text: "无时间戳的用户消息" },
        source: "ui",
      },
      0,
    ),
  );
  store.applyFact(
    envelope(38, {
      kind: "user_input_accepted",
      content: {
        storage: "inline",
        text: Array.from(
          { length: 4 },
          () =>
            "这是一条很长很长的用户消息，用来验证时间戳始终贴在首行最右侧而文本会在弹性内容列内自动换行，不会把时间戳挤到下一行。",
        ).join(""),
      },
      source: "ui",
    }),
  );
  store.applyFact(
    envelope(39, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: "带附件的普通用户消息" },
      source: "ui",
      attachments: [
        attachment("f".repeat(64), "image/png", 64 * 1024, IMAGE_SRC),
      ],
    }),
  );
  // ~keep 末位推理增量：构造「思考中」live 态。
  store.applyDelta({
    kind: "reasoning_delta",
    thread_id: FIXTURE_THREAD,
    correlation_id: "corr_fixture",
    step_index: 3,
    delta: "正在核对窄屏 64 列布局边界",
  });
}

const streamStore = createAppStore(new StreamFixtureTransport());
streamStore.thread.update((current) => ({ ...current, thread_id: FIXTURE_THREAD }));
seedStream(streamStore);
function fixtureItemId(snippet: string): string {
  const found = streamStore.transcript().find((item) => (item.text ?? "").includes(snippet));
  if (!found) throw new Error(`fixture item missing: ${snippet}`);
  return found.id;
}
export const STREAM_FIXTURE_ITEM_IDS = {
  continueUser: fixtureItemId("继续"),
  externalUser: fixtureItemId("插件注入的外部消息"),
  missingTimeUser: fixtureItemId("无时间戳的用户消息"),
  longTextUser: fixtureItemId("这是一条很长很长的用户消息"),
  attachmentUser: fixtureItemId("带附件的普通用户消息"),
  unclosedAssistant: fixtureItemId("待补架构图"),
} as const;
streamStore.dispatchNav({ type: "OPEN_THREAD" });
streamStore.dispatchNav({ type: "SCROLL_DETACH" });
streamStore.dispatchNav({ type: "STREAM_APPEND" });

const tabsStore = createAppStore(new MemoryMockTransport());
tabsStore.dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" });

mount(() => (
  <View testID={STREAM_FIXTURE_IDS.root} class="flex-1 bg-background">
    <TopTabs store={tabsStore} />
    <Transcript store={streamStore} />
  </View>
));
