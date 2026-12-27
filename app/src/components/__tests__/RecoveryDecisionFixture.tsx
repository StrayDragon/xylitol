// ~keep
// 崩溃恢复裁决夹具：注入 indeterminate_recovery 决策，验证三项中文收口操作与 recovery_resolved 回执。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { AttachThreadResponse, PendingDecisionProjection } from "../../protocol";

class RecoveryTransport extends MemoryMockTransport {
  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    const decision: PendingDecisionProjection = {
      decision_token: "dec_recovery",
      thread_id: base.thread.thread_id,
      tool_call_id: "tc_recovery",
      request_fact_id: "fact_req_recovery",
      correlation_id: "corr_recovery",
      policy_hash: "policy_recovery",
      request_kind: "indeterminate_recovery",
      request_summary: {
        wire_name: "bash",
        recovery_checkpoint_id: "cp_recovery",
        options: ["mark_completed", "mark_aborted", "replan_after_verify"],
      },
      status: "pending",
      expires_at_ms: Date.now() + 60_000,
      created_at_ms: Date.now(),
    };
    return { ...base, pending_decisions: [decision] };
  }
}

export const RECOVERY_DECISION_FIXTURE_IDS = {
  root: "recovery-decision-fixture",
} as const;

const store = createAppStore(new RecoveryTransport());

mount(() => (
  <View testID={RECOVERY_DECISION_FIXTURE_IDS.root} class="flex-1">
    <App store={store} />
  </View>
));
