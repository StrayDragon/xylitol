// ~keep
// 测试夹具：提交后保持 Running 态（只发 turn_started，不自动 turn_completed），用于验证 Follow-up 队列与排队预检。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type {
  AttachThreadResponse,
  CasRef,
  FactPayload,
  SwitchModelRequest,
  SwitchModelResponse,
} from "../../protocol";

class RunningTransport extends MemoryMockTransport {
  private factSeq = 1000;

  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    return { ...base, pending_decisions: [] };
  }

  private emitFixtureFact(threadId: string, payload: FactPayload): void {
    this.factSeq += 1;
    this.emitFact({
      global_seq: this.factSeq,
      thread_id: threadId,
      thread_seq: this.factSeq,
      fact_id: `fact_running_${this.factSeq}`,
      fact_type: "fixture.running",
      schema_version: 1,
      correlation_id: "corr_running",
      created_at_ms: Date.now(),
      payload,
    });
  }

  async submitInput(
    threadId: string,
    content: string,
    _idempotencyKey: string,
    attachments?: CasRef[],
  ): Promise<void> {
    this.emitFixtureFact(threadId, {
      kind: "user_input_accepted",
      content: { storage: "inline", text: content },
      attachments: attachments ?? [],
      source: "tui",
    });
    this.emitFixtureFact(threadId, { kind: "turn_started" });
  }

  async cancelTurn(threadId: string): Promise<void> {
    this.emitFixtureFact(threadId, { kind: "turn_cancelled", reason: "user_cancelled" });
  }

  async switchModel(req: SwitchModelRequest): Promise<SwitchModelResponse> {
    const base = await super.switchModel(req);
    if (req.dry_run) {
      return {
        ...base,
        recommended_mode: "auto",
        resolved_mode: "auto",
        effective_at: "next_turn",
        applied_immediately: false,
        dry_run: true,
        tool_manifest_changed: false,
        cold_cache_est_tokens: 0,
      };
    }
    return base;
  }
}

export const RUNNING_FIXTURE_IDS = {
  root: "running-fixture",
} as const;

export function RunningFixture() {
  const store = createAppStore(new RunningTransport());
  return (
    <View testID={RUNNING_FIXTURE_IDS.root} class="flex-1">
      <App store={store} />
    </View>
  );
}

mount(RunningFixture);
