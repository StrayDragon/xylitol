// ~keep
// 测试夹具：提供 Fork 源标线程与 5 态 MCP 状态，用于 ThreadsAndMcp 弹层的开-选-关闭环验证。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type {
  AttachThreadResponse,
  McpServerStatus,
  ThreadProjection,
  ThreadSummary,
} from "../../protocol";

function projection(threadId: string, title: string): ThreadProjection {
  return {
    thread_id: threadId,
    session_id: "sess_local_1",
    project_root: ".",
    status: "idle",
    head_thread_seq: 0,
    active_epoch_id: null,
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    title,
  };
}

class ForkTransport extends MemoryMockTransport {
  private readonly projections: Record<string, ThreadProjection> = {
    th_local_1: projection("th_local_1", "主干会话"),
    th_fork_1: projection("th_fork_1", "分叉线程"),
  };
  private readonly created: ThreadSummary[] = [];

  async createThread(
    req: Parameters<MemoryMockTransport["createThread"]>[0],
  ): Promise<AttachThreadResponse> {
    const created = await super.createThread(req);
    this.created.push({
      thread_id: created.thread.thread_id,
      session_id: created.thread.session_id ?? null,
      project_root: created.thread.project_root,
      parent_thread_id: req.parent_thread_id ?? null,
      status: created.thread.status,
      head_thread_seq: created.thread.head_thread_seq,
      active_model_id: "neutral",
      title: req.title ?? created.thread.title ?? null,
      updated_at_ms: Date.now(),
    });
    return created;
  }

  async attachThread(
    _projectRoot: string,
    _sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const target = (threadId && this.projections[threadId]) || this.projections.th_local_1;
    return {
      thread: { ...target },
      active_epoch: null,
      pending_decisions: [],
    };
  }

  async listThreads(_projectRoot?: string): Promise<ThreadSummary[]> {
    return [
      {
        thread_id: "th_local_1",
        session_id: "sess_local_1",
        project_root: ".",
        parent_thread_id: null,
        status: "idle",
        head_thread_seq: 0,
        active_model_id: "neutral",
        title: "主干会话",
        updated_at_ms: 1,
      },
      {
        thread_id: "th_fork_1",
        session_id: "sess_local_1",
        project_root: ".",
        parent_thread_id: "th_local_1",
        status: "idle",
        head_thread_seq: 0,
        active_model_id: "neutral",
        title: "分叉线程",
        updated_at_ms: 2,
      },
      ...this.created,
    ];
  }

  async getMcpStatus(): Promise<McpServerStatus[]> {
    return [
      { server_id: "s_ready", phase: "ready", tool_count: 2, generation: 1 },
      { server_id: "s_connecting", phase: "connecting", tool_count: 0, generation: 1 },
      { server_id: "s_auth", phase: "needs_auth", tool_count: 0, generation: 1 },
      { server_id: "s_disabled", phase: "disabled", tool_count: 0, generation: 1 },
      { server_id: "s_failed", phase: "failed", tool_count: 0, generation: 1, last_error: "boom" },
    ];
  }
}

export const FORK_THREADS_FIXTURE_IDS = {
  root: "fork-threads-fixture",
} as const;

export function ForkThreadsFixture() {
  const store = createAppStore(new ForkTransport());
  return (
    <View testID={FORK_THREADS_FIXTURE_IDS.root} class="flex-1">
      <App store={store} />
    </View>
  );
}

mount(ForkThreadsFixture);
