// ~keep
// 本文件是纯本地内存 Mock：只为验证 `nsh` 跨端工程链路（TUI 与 Web 同源渲染），
// 不含任何 Host 协议、RPC 或核心状态机。等 Host CS 协议定稿后整份替换。

import { signal, type Signal } from "nsh";

export interface MockWorkspace {
  name: string;
  root: string;
}

export type WorkstreamState = "idle" | "running" | "blocked";

export interface MockWorkstream {
  id: string;
  title: string;
  state: WorkstreamState;
}

export interface MockMeter {
  inputTokens: number;
  outputTokens: number;
  elapsedMs: number;
}

export interface MockMcp {
  connected: number;
  total: number;
}

export interface MockMessage {
  id: number;
  role: "user" | "assistant" | "system";
  text: string;
}

/** [[ContextEpoch]] 的里程碑视图：绑定 `[start_seq, end_seq]`，卡片只读展示。 ~keep */
export interface MockEpoch {
  id: string;
  startSeq: number;
  endSeq: number;
  strategy: string;
  artifacts: {
    goal: string;
    decisions: string[];
    evidence: string[];
  };
}

// ~keep
// 声明式 Surface Payload：客户端中立的结构化 UI 原语，TUI 与 Web 渲染同一份数据。
// 它刻意不含任何可执行动态 TSX——这是 V1 的安全边界，不是实现偷懒。
export type SurfacePayload = ApprovalPayload | DiffPayload;

export interface ApprovalPayload {
  kind: "approval";
  id: string;
  title: string;
  tool: string;
  risk: "low" | "medium" | "high";
  summary: string;
  actions: ApprovalAction[];
}

export interface ApprovalAction {
  id: string;
  label: string;
  role: "default" | "cancel" | "destructive";
}

export interface DiffPayload {
  kind: "diff";
  id: string;
  title: string;
  files: DiffFile[];
}

export interface DiffFile {
  path: string;
  status: "added" | "modified" | "deleted";
  lines: DiffLine[];
}

export interface DiffLine {
  kind: "add" | "del" | "ctx";
  text: string;
}

// ~keep
// 一个挂载实例的全部 Mock 状态与动作。状态刻意做成实例级而非模块级：
// 同一进程里 TUI 与 Web 各自的挂载互不串味，无头测试也不会互相污染。
export interface MockHarness {
  workspace: MockWorkspace;
  workstream: Signal<MockWorkstream>;
  mcp: MockMcp;
  meter: Signal<MockMeter>;
  transcript: Signal<MockMessage[]>;
  started: Signal<boolean>;
  draft: Signal<string>;
  epoch: MockEpoch;
  surface: Signal<SurfacePayload | null>;
  submit(text: string): void;
  decide(actionId: string): void;
}

const WORKSPACE: MockWorkspace = {
  name: "xylitol",
  root: "~/Projects/xylitol",
};

const EPOCH: MockEpoch = {
  id: "epoch-7",
  startSeq: 128,
  endSeq: 402,
  strategy: "Tool Result Clearing → 轻量摘要回水",
  artifacts: {
    goal: "跑通 nsh TUI 与 Web 同源最小链路",
    decisions: [
      "审批与 Diff 走声明式 Surface Payload，不下发动态 TSX",
      "空态永不写入历史流",
    ],
    evidence: ["cargo build -p xylitol-cli 通过", "nsh package --target web 产出静态站点"],
  },
};

const APPROVAL: ApprovalPayload = {
  kind: "approval",
  id: "approval-1",
  title: "允许写入工作区？",
  tool: "fs.write",
  risk: "medium",
  summary: "app/src/components/Footer.tsx · 覆写 12 行",
  actions: [
    { id: "approve", label: "批准", role: "default" },
    { id: "reject", label: "拒绝", role: "destructive" },
  ],
};

const DIFF: DiffPayload = {
  kind: "diff",
  id: "diff-1",
  title: "app/src/components/Footer.tsx",
  files: [
    {
      path: "app/src/components/Footer.tsx",
      status: "modified",
      lines: [
        { kind: "ctx", text: "export function Footer(props: FooterProps) {" },
        { kind: "del", text: '  return <Text>{props.state}</Text>;' },
        { kind: "add", text: "  return <Text>{summary(props)}</Text>;" },
        { kind: "ctx", text: "}" },
      ],
    },
  ],
};

export function createMockHarness(): MockHarness {
  const workstream = signal<MockWorkstream>({
    id: "ws-1",
    title: "nsh 跨端链路排雷",
    state: "running",
  });
  const meter = signal<MockMeter>({
    inputTokens: 12_480,
    outputTokens: 3_210,
    elapsedMs: 94_000,
  });
  const transcript = signal<MockMessage[]>([]);
  const started = signal(false);
  const draft = signal("");
  const surface = signal<SurfacePayload | null>(APPROVAL);
  let nextId = 1;

  const push = (role: MockMessage["role"], text: string) => {
    transcript.update((rows) => [...rows, { id: nextId++, role, text }]);
  };

  return {
    workspace: WORKSPACE,
    workstream,
    mcp: { connected: 2, total: 3 },
    meter,
    transcript,
    started,
    draft,
    epoch: EPOCH,
    surface,
    submit(text) {
      const trimmed = text.trim();
      if (trimmed === "") return;
      // ~keep 同帧退场：先置位 started 再入流，空态既不留痕也不参与后续布局。
      started.set(true);
      draft.set("");
      push("user", trimmed);
      push("assistant", "Mock 回复：Host 尚未接线，这里只有本地内存状态。");
      meter.update((m) => ({ ...m, outputTokens: m.outputTokens + 42 }));
    },
    decide(actionId) {
      const pending = surface();
      if (pending?.kind !== "approval") return;
      const action = pending.actions.find((item) => item.id === actionId);
      if (!action) return;
      if (action.role === "destructive") {
        push("system", `已${action.label}：${pending.tool}`);
        surface.set(null);
        return;
      }
      push("system", `已${action.label}：${pending.tool} · 等待复核补丁`);
      surface.set(DIFF);
    },
  };
}

export function footerLine(harness: MockHarness): string {
  const stream = harness.workstream();
  const meter = harness.meter();
  const state = STREAM_LABEL[stream.state];
  return `${state} · MCP ${harness.mcp.connected}/${harness.mcp.total} · ${formatTokens(meter)} · ${formatElapsed(meter.elapsedMs)}`;
}

export const STREAM_LABEL: Record<WorkstreamState, string> = {
  idle: "空闲",
  running: "执行中",
  blocked: "待审批",
};

function formatTokens(meter: MockMeter): string {
  const total = meter.inputTokens + meter.outputTokens;
  return `tok ${(total / 1000).toFixed(1)}k`;
}

function formatElapsed(ms: number): string {
  const seconds = Math.round(ms / 1000);
  const minutes = Math.floor(seconds / 60);
  return `${minutes}m${String(seconds % 60).padStart(2, "0")}s`;
}
