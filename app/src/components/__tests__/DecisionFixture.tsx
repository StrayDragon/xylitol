// ~keep
// 测试夹具：挂载 App 并注入通用结构化审批决策与断连态，用于验证 DecisionCard 通用字段与 InlineBanner 接入。

import { effect, mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { AttachThreadResponse, PendingDecisionProjection } from "../../protocol";

class DecisionTransport extends MemoryMockTransport {
  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    const decision: PendingDecisionProjection = {
      decision_token: "dec_generic",
      thread_id: base.thread.thread_id,
      tool_call_id: "tc_generic",
      request_fact_id: "fact_req_generic",
      correlation_id: "corr_generic",
      policy_hash: "policy_v1",
      request_kind: "DriverEscalation",
      request_summary: {
        command: "cargo fetch --locked",
        path: "crates/xylitol-cli/src/bridge.rs",
        reason: "请求访问 crates.io 拉取缺失依赖",
        risk_level: "medium",
        scope: "once",
        host: "index.crates.io",
        policy_hash: "8f31c9",
      },
      status: "pending",
      expires_at_ms: Date.now() + 2_000,
      created_at_ms: Date.now(),
    };
    return { ...base, pending_decisions: [decision] };
  }
}

export const DECISION_FIXTURE_IDS = {
  root: "decision-fixture",
} as const;

export function DecisionFixture() {
  const store = createAppStore(new DecisionTransport());
  // ~keep 夹具维持 reconnecting 注入态，避免真实 bootstrap 成功连接后把断连 Banner 覆盖为 connected。
  effect(() => {
    if (store.connectionState() !== "reconnecting") {
      store.setConnectionState("reconnecting");
    }
  });
  return (
    <View testID={DECISION_FIXTURE_IDS.root} class="flex-1">
      <App store={store} />
    </View>
  );
}

mount(DecisionFixture);
