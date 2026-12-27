// ~keep
// 实例级响应式前端状态仓库：严格消费 FactEnvelope + EphemeralDelta，带 Watermark 去重水位。

import { batch, Storage, signal, type Signal } from "nsh";
import {
  normalizeSurfacePayload,
  payloadText,
  type AbortReason,
  type AttachThreadResponse,
  type CasRef,
  type CompactEpochResponse,
  type ContextEpochProjection,
  type CreateThreadRequest,
  type DecisionOutcome,
  type EphemeralDelta,
  type EpochRollup,
  type FactEnvelope,
  type FinishReason,
  type ListModelsResponse,
  type McpServerStatus,
  type ModelCatalogView,
  type NestedCallAuditEntry,
  type PendingDecisionProjection,
  type PresenceEntry,
  type Principal,
  type PrincipalRole,
  type ProjectFileEntry,
  type ProjectSummary,
  type PutCasBlobRequest,
  type ReadCasBlobResponse,
  type ResourceMeter,
  type SideEffectClass,
  type SkillSummary,
  type SurfaceAction,
  type SurfacePatchInput,
  type SurfacePayload,
  type SwitchModelRequest,
  type SwitchModelResponse,
  type TaskHeartbeat,
  type ThreadProjection,
  type ThreadStatus,
  type ThreadSummary,
} from "./protocol";
import {
  createDefaultTransport,
  MAX_CAS_BLOB_BYTES,
  type HostTransport,
  type StreamHandlers,
} from "./transport";
import {
  createUiNavigationMachine,
  isSameNavigationState,
  projectNavigationSnapshot,
  type DocksState,
  type InspectTab,
  type TransitionResult,
  type UiNavigationEffect,
  type UiNavigationEvent,
  type UiNavigationState,
} from "./navigation";
import {
  defaultKeymapBindings,
  validateActionId,
  validateKeybinding,
  type KeymapBinding,
} from "./keymap";
import { mountPureMachine } from "./state/machine";

export type { DocksState, InspectTab, UiNavigationEvent, UiNavigationState };

export type ThemeMode = "system" | "light" | "dark";

export type ToastVariant = "info" | "success" | "warning" | "error";

export interface ToastItem {
  id: string;
  message: string;
  variant: ToastVariant;
  created_at_ms: number;
}

export interface MermaidRenderState {
  source: string;
  width: number;
  status: "loading" | "ready" | "fallback";
  lines: string[] | null;
}

export interface LightboxState {
  id: string;
  src: string;
  label: string;
  zoom: number;
}

export interface DockState {
  open: boolean;
  widget: string;
}

export interface FollowUpItem {
  id: string;
  thread_id: string;
  content: string;
  text: string;
  idempotency_key: string;
  attachments?: CasRef[];
  created_at_ms: number;
}

export interface PasteChip {
  id: string;
  text: string;
  lines: number;
  expanded: boolean;
}

export interface ModelPreflightResult {
  seq: number;
  queryKey: string;
  modelId: string;
  reasoningEffort: string | null;
  response: SwitchModelResponse;
  state: ModelSwitchState;
}

export type ModelSwitchState = "in_place" | "handoff" | "queued";

export interface ReasoningEffortValidation {
  ok: boolean;
  value?: string;
  error?: string;
}

export interface ModelSwitchPreflightInput {
  threadStatus: ThreadStatus;
  targetModel?: Pick<ModelCatalogView, "matches_active_tool_manifest"> | null;
  recommendedMode?: string | null;
}

export type ConnectionState = "connected" | "reconnecting" | "disconnected";

export const FRAME_TICKET_TTL_MS = 30_000;
export const CAS_PAGE_MAX_BYTES = 64 * 1024;

export interface FrameTicketRecord {
  surfaceId: string;
  url: string;
  issuedAtMs: number;
  expiresAtMs: number;
  seq: number;
}

export type TranscriptSystemKind =
  | "info"
  | "error"
  | "decision"
  | "rewind"
  | "skill"
  | "cancel"
  | "indeterminate"
  | "turn_summary";

export interface OutputStreamChunk {
  stream: string;
  text: string;
}

export interface TurnSummaryMetrics {
  steps: number;
  durationMs: number;
  totalTokens: number;
}

export interface TranscriptItem {
  id: string;
  role: "user" | "assistant" | "tool" | "system" | "epoch";
  systemKind?: TranscriptSystemKind;
  epochKind?: "compacted" | "handoff";
  createdAtMs?: number;
  isSteer?: boolean;
  title?: string;
  text: string;
  source?: string;
  attachments?: CasRef[];
  modelId?: string | null;
  reasoningEffort?: string | null;
  reasoningText?: string;
  reasoningDurationMs?: number;
  finishReason?: FinishReason | string | null;
  epochId?: string;
  rollup?: EpochRollup | null;
  isError?: boolean;
  errorRetryable?: boolean;
  toolCallId?: string;
  wireName?: string;
  sideEffect?: SideEffectClass | string;
  status?: "planned" | "running" | "completed" | "aborted";
  abortReason?: AbortReason | string;
  durationMs?: number;
  argumentsText?: string;
  outputText?: string;
  outputChunks?: OutputStreamChunk[];
  exitCode?: number | null;
  expanded?: boolean;
  loadedTail?: boolean;
  offset?: number;
  casRef?: CasRef | null;
  nestedCalls?: NestedCallAuditEntry[];
  skillName?: string;
  invalidatedVerificationCount?: number;
  turnSummary?: TurnSummaryMetrics;
}

export interface AppStore {
  readonly transport: HostTransport;
  readonly project: Signal<ProjectSummary>;
  readonly thread: Signal<ThreadProjection>;
  readonly threads: Signal<ThreadSummary[]>;
  readonly activeEpoch: Signal<ContextEpochProjection | null>;
  readonly pendingDecisions: Signal<PendingDecisionProjection[]>;
  readonly mcpStatuses: Signal<McpServerStatus[]>;
  readonly principal: Signal<Principal>;
  readonly presences: Signal<PresenceEntry[]>;
  readonly meter: Signal<ResourceMeter>;
  readonly transcript: Signal<TranscriptItem[]>;
  readonly rawFacts: Signal<FactEnvelope[]>;
  readonly streamingText: Signal<string>;
  readonly reasoningText: Signal<string>;
  readonly taskHeartbeat: Signal<TaskHeartbeat | null>;
  readonly surfaces: Signal<SurfacePayload[]>;
  readonly started: Signal<boolean>;
  readonly compactionLabel: Signal<string>;
  readonly lastGlobalSeq: Signal<number>;
  readonly models: Signal<ListModelsResponse | null>;
  readonly activeReasoningEffort: Signal<string | null>;
  readonly followUpQueues: Signal<Record<string, FollowUpItem[]>>;
  readonly followUpPaused: Signal<Record<string, boolean>>;
  readonly nav: () => UiNavigationState;
  readonly inspectTab: Signal<InspectTab>;
  readonly docks: Signal<DocksState>;
  readonly toasts: Signal<ToastItem[]>;
  readonly frameTickets: Signal<Record<string, FrameTicketRecord>>;
  readonly themeMode: Signal<ThemeMode>;
  readonly expandedItemIds: Signal<Record<string, boolean>>;
  readonly connectionState: Signal<ConnectionState>;
  readonly lightbox: Signal<LightboxState | null>;
  readonly mermaidBlocks: Signal<Record<string, MermaidRenderState>>;
  readonly composerDraft: Signal<string>;
  readonly composerAttachments: Signal<CasRef[]>;
  readonly composerPasteChips: Signal<PasteChip[]>;
  readonly composerHistory: Signal<string[]>;
  readonly composerFocusRequest: Signal<number>;
  readonly completionFiles: Signal<ProjectFileEntry[]>;
  readonly completionSkills: Signal<SkillSummary[]>;
  readonly modelPreflight: Signal<ModelPreflightResult | null>;
  readonly keybindings: Signal<KeymapBinding[]>;
  bootstrap(): Promise<void>;
  dispatchNav(event: UiNavigationEvent): TransitionResult;
  isReadOnly(): boolean;
  isMissingApiKey(): boolean;
  setConnectionState(state: ConnectionState): void;
  isItemExpanded(id: string): boolean;
  setItemExpanded(id: string, expanded: boolean): void;
  toggleItemExpanded(id: string): boolean;
  submit(text: string, attachments?: CasRef[]): void;
  cancel(): void;
  resolveDecision(token: string, approve: boolean): void;
  patchSurface(
    surfaceId: string,
    patch: SurfacePatchInput,
    expectedRevision?: number,
  ): Promise<SurfacePayload | null>;
  triggerSurfaceAction(
    surface: SurfacePayload,
    action: SurfaceAction,
    pendingPatch?: SurfacePatchInput,
  ): void;
  openRichView(surface: SurfacePayload): Promise<void>;
  requestFrameTicket(surfaceId: string): Promise<FrameTicketRecord | null>;
  readCasBlob(
    blake3: string,
    offset?: number,
    maxBytes?: number,
  ): Promise<ReadCasBlobResponse | null>;
  applyFact(env: FactEnvelope): void;
  applyDelta(delta: EphemeralDelta): void;
  dispose(): void;
  refreshModels(): Promise<ListModelsResponse | null>;
  refreshThreads(): Promise<ThreadSummary[]>;
  preflightModelSwitch(modelId: string, model?: ModelCatalogView): ModelSwitchState;
  switchModel(
    req: Omit<SwitchModelRequest, "thread_id"> & { thread_id?: string },
  ): Promise<SwitchModelResponse | null>;
  compactEpoch(instructions?: string): Promise<CompactEpochResponse | null>;
  newThread(req?: Partial<CreateThreadRequest>): Promise<AttachThreadResponse | null>;
  switchThread(threadId: string): Promise<AttachThreadResponse | null>;
  followUpsFor(threadId?: string): FollowUpItem[];
  enqueueFollowUp(
    threadIdOrContent: string,
    content?: string,
    attachments?: CasRef[],
  ): FollowUpItem | null;
  editFollowUp(threadIdOrItemId: string, itemIdOrContent: string, content?: string): boolean;
  removeFollowUp(threadIdOrItemId: string, itemId?: string): boolean;
  promoteFollowUp(threadIdOrItemId: string, itemId?: string): Promise<boolean>;
  resumeFollowUpQueue(threadId?: string): Promise<boolean>;
  setToolExpanded(toolCallId: string, expanded: boolean): boolean;
  toggleToolExpanded(toolCallId: string): boolean;
  readCasTail(toolCallId: string, maxBytes?: number): Promise<ReadCasBlobResponse | null>;
  readCasMore(toolCallId: string, maxBytes?: number): Promise<ReadCasBlobResponse | null>;
  renderMermaid(
    source: string,
    width: number,
    cacheKey?: string,
  ): Promise<string[] | null>;
  openLightbox(id: string, src: string, label: string): void;
  closeLightbox(): void;
  setLightboxZoom(zoom: number): void;
  zoomLightbox(delta: number): void;
  setInspectTab(tab: InspectTab): void;
  toggleDock(side: "left" | "right"): void;
  setDockWidget(side: "left" | "right", widget: string): void;
  swapDocks(): void;
  pushToast(message: string, variant?: ToastVariant, durationMs?: number): string;
  dismissToast(id: string): void;
  setThemeMode(mode: ThemeMode): void;
  setComposerDraft(text: string): void;
  clearComposerDraft(): void;
  pushComposerHistory(text: string): void;
  addComposerAttachment(ref: CasRef): void;
  removeComposerAttachment(blake3: string): void;
  addComposerPasteChip(text: string): void;
  toggleComposerPasteChip(id: string): void;
  removeComposerPasteChip(id: string): void;
  putCasBlob(req: PutCasBlobRequest): Promise<CasRef | null>;
  listProjectFiles(query?: string): Promise<ProjectFileEntry[]>;
  listSkills(): Promise<SkillSummary[]>;
  previewModelSwitch(
    modelId: string,
    reasoningEffort?: string | null,
  ): Promise<ModelPreflightResult | null>;
  requestComposerFocus(): void;
  setKeybinding(
    actionId: string,
    binding: string,
  ): { valid: boolean; normalized: string; reason?: string };
}

export const THREAD_STATUS_LABEL: Record<ThreadStatus, string> = {
  idle: "空闲",
  running: "执行中",
  waiting_decision: "待决策",
  needs_recovery: "待恢复",
  budget_exhausted: "预算熔断",
  archived: "已归档",
};

function basename(path: string): string {
  const clean = path.replace(/\/+$/, "");
  const parts = clean.split("/");
  return parts[parts.length - 1] || clean || "project";
}

function parsePresenceRole(clientKind: string): PrincipalRole | undefined {
  const role = clientKind.split(":")[1];
  if (role === "viewer" || role === "participant" || role === "editor" || role === "admin") {
    return role;
  }
  return undefined;
}

function errorMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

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

export function validateReasoningEffort(
  effort: string | undefined,
  levels: readonly string[],
): ReasoningEffortValidation {
  if (effort === undefined) {
    return { ok: true, value: undefined };
  }
  if (effort === "") {
    return { ok: true, value: "" };
  }
  if (levels.includes(effort)) {
    return { ok: true, value: effort };
  }
  return {
    ok: false,
    error: `reasoning_effort \`${effort}\` 不在可选档位 [${levels.join(", ")}] 内`,
  };
}

export function preflightModelSwitch(input: ModelSwitchPreflightInput): ModelSwitchState {
  if (input.threadStatus !== "idle") {
    return "queued";
  }
  if (
    input.recommendedMode === "handoff" ||
    input.targetModel?.matches_active_tool_manifest === false
  ) {
    return "handoff";
  }
  return "in_place";
}

function base64DecodedByteLength(value: string): number {
  const length = /\s/.test(value) ? value.replace(/\s+/g, "").length : value.length;
  if (length === 0) return 0;
  let padding = 0;
  if (value.endsWith("==")) padding = 2;
  else if (value.endsWith("=")) padding = 1;
  return Math.floor((length * 3) / 4) - padding;
}

export function classifySwitchResponse(response: SwitchModelResponse): ModelSwitchState {
  if (response.effective_at === "next_turn") return "queued";
  if (!response.dry_run && !response.applied_immediately) return "queued";
  if (response.recommended_mode === "handoff" || response.resolved_mode === "handoff") {
    return "handoff";
  }
  return "in_place";
}

const PREVIEW_PRINCIPAL_STORAGE_KEY = "xylitol.preview.principal";

async function readPreviewPrincipal(): Promise<Principal | null> {
  try {
    const raw = await Storage.getItem(PREVIEW_PRINCIPAL_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<Principal>;
    if (typeof parsed.actor_id !== "string") return null;
    if (
      parsed.role !== "viewer" &&
      parsed.role !== "participant" &&
      parsed.role !== "editor" &&
      parsed.role !== "admin"
    ) {
      return null;
    }
    return {
      actor_id: parsed.actor_id,
      role: parsed.role,
      scope: parsed.scope,
      invite_id: parsed.invite_id ?? null,
    };
  } catch {
    return null;
  }
}

const PREVIEW_SURFACES_STORAGE_KEY = "xylitol.preview.surfaces";

async function readPreviewSurfaces(): Promise<SurfacePayload[] | null> {
  try {
    const raw = await Storage.getItem(PREVIEW_SURFACES_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return null;
    const rows: SurfacePayload[] = [];
    for (const item of parsed) {
      const payload = normalizeSurfacePayload(item as Partial<SurfacePayload>);
      if (payload) rows.push(payload);
    }
    return rows;
  } catch {
    return null;
  }
}

function upsertSurface(list: SurfacePayload[], next: SurfacePayload): SurfacePayload[] {
  const filtered = list.filter((surface) => surface.surface_id !== next.surface_id);
  return [...filtered, next];
}

interface RichOverlayOpenOptions {
  surfaceId: string;
  frameUrl: string;
  title?: string;
  role: PrincipalRole;
  state: SurfacePayload;
  onPatch?: (patch: SurfacePatchInput) => void;
  onAction?: (actionId: string, prompt?: string) => void;
  onClose?: () => void;
}

interface RichOverlayApi {
  open(options: RichOverlayOpenOptions): void;
  update(options: { surfaceId: string; state: SurfacePayload }): void;
  close(surfaceId: string): void;
}

function richOverlayApi(): RichOverlayApi | null {
  const parent = (globalThis as { parent?: { __xylitolOverlay?: RichOverlayApi } }).parent;
  return parent?.__xylitolOverlay ?? null;
}

export function createAppStore(customTransport?: HostTransport): AppStore {
  const transport = customTransport ?? createDefaultTransport();
  const project = signal<ProjectSummary>({
    name: basename(transport.projectRoot),
    root: transport.projectRoot,
  });
  const thread = signal<ThreadProjection>({
    thread_id: "",
    session_id: null,
    project_root: transport.projectRoot,
    status: "idle",
    head_thread_seq: 0,
    active_epoch_id: null,
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    title: "默认线程",
  });
  const threads = signal<ThreadSummary[]>([]);
  const activeEpoch = signal<ContextEpochProjection | null>(null);
  const pendingDecisions = signal<PendingDecisionProjection[]>([]);
  const mcpStatuses = signal<McpServerStatus[]>([]);
  const principal = signal<Principal>({
    actor_id: "local",
    role: "admin",
    scope: { kind: "all" },
    invite_id: null,
  });
  const presences = signal<PresenceEntry[]>([]);
  const meter = signal<ResourceMeter>({
    total_input_tokens: 0,
    total_output_tokens: 0,
    total_cached_tokens: 0,
    total_cost_micros: 0,
    active_context_tokens_est: 0,
    elapsed_ms: 0,
  });
  const transcript = signal<TranscriptItem[]>([]);
  const rawFacts = signal<FactEnvelope[]>([]);
  const streamingText = signal("");
  const reasoningText = signal("");
  const taskHeartbeat = signal<TaskHeartbeat | null>(null);
  const surfaces = signal<SurfacePayload[]>([]);
  const started = signal(false);
  const compactionLabel = signal("上下文整理");
  const lastGlobalSeq = signal(0);
  const models = signal<ListModelsResponse | null>(null);
  const activeReasoningEffort = signal<string | null>(null);
  const followUpQueues = signal<Record<string, FollowUpItem[]>>({});
  const followUpPaused = signal<Record<string, boolean>>({});
  const navMachine = mountPureMachine(createUiNavigationMachine(), {
    project: projectNavigationSnapshot,
    isSameState: isSameNavigationState,
  });
  const nav = navMachine.state;
  const inspectTab = signal<InspectTab>("traceAndDiff");
  const docks = signal<DocksState>({
    left: { open: false, widget: "threads" },
    right: { open: false, widget: "inspectSummary" },
  });
  const toasts = signal<ToastItem[]>([]);
  const frameTickets = signal<Record<string, FrameTicketRecord>>({});
  const themeMode = signal<ThemeMode>("system");
  const expandedItemIds = signal<Record<string, boolean>>({});
  const connectionState = signal<ConnectionState>("connected");
  const lightbox = signal<LightboxState | null>(null);
  const mermaidBlocks = signal<Record<string, MermaidRenderState>>({});
  const composerDraft = signal("");
  const composerAttachments = signal<CasRef[]>([]);
  const composerPasteChips = signal<PasteChip[]>([]);
  const composerHistory = signal<string[]>([]);
  const composerFocusRequest = signal(0);
  const completionFiles = signal<ProjectFileEntry[]>([]);
  const completionSkills = signal<SkillSummary[]>([]);
  const modelPreflight = signal<ModelPreflightResult | null>(null);
  const keybindings = signal<KeymapBinding[]>(defaultKeymapBindings());

  const seenGlobalSeqs = new Set<number>();
  let unsubscribe: (() => void) | null = null;
  let localCounter = 1;
  let followUpCounter = 1;
  let toastCounter = 1;
  let pasteChipCounter = 1;
  let fileQuerySeq = 0;
  let fileQueryKey = "";
  let skillQuerySeq = 0;
  let skillQueryKey = "";
  let preflightSeq = 0;
  let preflightQueryKey = "";
  let frameTicketSeq = 0;
  const frameTicketSeqBySurface: Record<string, number> = {};
  const casReadSeqByBlake3: Record<string, number> = {};
  const richOpen = new Set<string>();
  const autoDequeueInFlight = new Set<string>();
  const toastTimers = new Map<string, ReturnType<typeof setTimeout>>();
  const threadStatusById: Record<string, ThreadStatus> = {};
  let reasoningStartedAtMs: number | null = null;
  let turnStartedAtMs: number | null = null;
  let turnStartTokens = 0;
  let lastFailedLlmError: string | null = null;

  const dispatchNav = (event: UiNavigationEvent): TransitionResult => {
    const prevOverlay = nav().overlay;
    const prevToast = nav().toast;
    const res = navMachine.dispatch(event);
    const effects = res.effects.filter(
      (e): e is UiNavigationEffect =>
        e === "clear_draft" || e === "cancel_turn_and_pause_queue",
    );
    if (res.changed) {
      batch(() => {
        inspectTab.set(res.state.context.inspectTab);
        docks.set(res.state.context.docks);
      });
    }
    if (prevOverlay === "imageLightbox" && res.state.overlay === "none" && lightbox() !== null) {
      lightbox.set(null);
    }
    if (prevToast === "visible" && res.state.toast === "idle" && toasts().length > 0) {
      for (const timer of toastTimers.values()) clearTimeout(timer);
      toastTimers.clear();
      toasts.set([]);
    }
    for (const effect of effects) {
      if (effect === "clear_draft") clearComposerDraft();
      if (effect === "cancel_turn_and_pause_queue") cancel();
    }
    if (prevOverlay !== "none" && res.state.overlay === "none") {
      composerFocusRequest.update((n) => n + 1);
    }
    return { state: res.state, effects, changed: res.changed };
  };

  const syncNavFlags = (patch: {
    isReadOnly?: boolean;
    hasDraft?: boolean;
    isRunning?: boolean;
    hasPendingDecision?: boolean;
  }) => {
    dispatchNav({ type: "SYNC_FLAGS", ...patch });
  };

  const rememberThreadStatus = (threadId: string, status: ThreadStatus) => {
    if (threadId) threadStatusById[threadId] = status;
  };

  const setThreadStatus = (threadId: string, status: ThreadStatus) => {
    if (!threadId) return;
    rememberThreadStatus(threadId, status);
    thread.update((current) =>
      current.thread_id === threadId ? { ...current, status } : current,
    );
    if (thread().thread_id === threadId) {
      syncNavFlags({ isRunning: status === "running" });
    }
  };

  // ~keep 乐观 running 会让首个 user_input_accepted 误判为 steer；按提交顺序记录本次提交前是否已在运行。
  interface PendingSelfInput {
    steer: boolean;
  }
  const pendingSelfInputs: Record<string, PendingSelfInput[]> = {};
  const beginSelfSubmission = (threadId: string): PendingSelfInput => {
    const status =
      threadStatusById[threadId] ??
      (thread().thread_id === threadId ? thread().status : "idle");
    const entry: PendingSelfInput = { steer: status === "running" };
    (pendingSelfInputs[threadId] ??= []).push(entry);
    return entry;
  };
  const cancelSelfSubmission = (threadId: string, entry: PendingSelfInput) => {
    const list = pendingSelfInputs[threadId];
    if (!list) return;
    const index = list.indexOf(entry);
    if (index >= 0) list.splice(index, 1);
    if (list.length === 0) delete pendingSelfInputs[threadId];
  };
  const takeSelfSubmissionSteer = (threadId: string): boolean | null => {
    const list = pendingSelfInputs[threadId];
    if (!list || list.length === 0) return null;
    const entry = list.shift()!;
    if (list.length === 0) delete pendingSelfInputs[threadId];
    return entry.steer;
  };

  const pushItem = (item: Omit<TranscriptItem, "id">) => {
    transcript.update((rows) => [...rows, { ...item, id: `item_${localCounter++}` }]);
  };

  const isReadOnly = () => principal().role === "viewer";

  const syncComposerFlags = () => {
    syncNavFlags({
      hasDraft:
        composerDraft().trim().length > 0 ||
        composerAttachments().length > 0 ||
        composerPasteChips().length > 0,
    });
  };

  const setComposerDraft = (text: string) => {
    composerDraft.set(text);
    syncComposerFlags();
  };

  const clearComposerDraft = () => {
    batch(() => {
      composerDraft.set("");
      composerAttachments.set([]);
      composerPasteChips.set([]);
    });
    syncComposerFlags();
  };

  const pushComposerHistory = (text: string) => {
    const trimmed = text.trim();
    if (!trimmed) return;
    composerHistory.update((rows) => {
      const last = rows[rows.length - 1];
      if (last === trimmed) return rows;
      return [...rows.slice(-49), trimmed];
    });
  };

  const addComposerAttachment = (ref: CasRef) => {
    composerAttachments.update((rows) => {
      if (rows.some((item) => item.blake3 === ref.blake3)) return rows;
      return [...rows, ref];
    });
    syncComposerFlags();
  };

  const removeComposerAttachment = (blake3: string) => {
    composerAttachments.update((rows) => rows.filter((item) => item.blake3 !== blake3));
    syncComposerFlags();
  };

  const addComposerPasteChip = (text: string) => {
    const lines = text.split("\n").length;
    const chip: PasteChip = {
      id: `paste_${pasteChipCounter++}`,
      text,
      lines,
      expanded: false,
    };
    composerPasteChips.update((rows) => [...rows, chip]);
    syncComposerFlags();
  };

  const toggleComposerPasteChip = (id: string) => {
    composerPasteChips.update((rows) =>
      rows.map((chip) => (chip.id === id ? { ...chip, expanded: !chip.expanded } : chip)),
    );
  };

  const removeComposerPasteChip = (id: string) => {
    composerPasteChips.update((rows) => rows.filter((chip) => chip.id !== id));
    syncComposerFlags();
  };

  const putCasBlob = async (req: PutCasBlobRequest): Promise<CasRef | null> => {
    if (isReadOnly()) {
      pushToast("只读模式无法上传附件", "error");
      return null;
    }
    if (typeof req.local_path === "string" && req.local_path.length > 0) {
      pushToast("附件只接受剪贴板字节，不支持本地路径", "error");
      return null;
    }
    if (typeof req.data_base64 !== "string" || req.data_base64.length === 0) {
      pushToast("附件内容为空", "error");
      return null;
    }
    if (base64DecodedByteLength(req.data_base64) > MAX_CAS_BLOB_BYTES) {
      pushToast("附件超过 16 MiB 上限", "error");
      return null;
    }
    try {
      const response = await transport.putCasBlob(req);
      return response.cas_ref;
    } catch (err) {
      pushToast(`附件上传失败：${errorMessage(err)}`, "error");
      return null;
    }
  };

  const listProjectFiles = async (query?: string): Promise<ProjectFileEntry[]> => {
    const q = (query ?? "").trim();
    const key = `${thread().thread_id || "th_local_1"}:${q}`;
    const seq = ++fileQuerySeq;
    fileQueryKey = key;
    try {
      const rows = await transport.listProjectFiles({
        thread_id: thread().thread_id || null,
        project_root: transport.projectRoot,
        query: q || null,
        limit: 50,
      });
      if (seq !== fileQuerySeq || key !== fileQueryKey) return rows;
      completionFiles.set(rows);
      return rows;
    } catch {
      return [];
    }
  };

  const listSkills = async (): Promise<SkillSummary[]> => {
    const key = transport.projectRoot;
    const seq = ++skillQuerySeq;
    skillQueryKey = key;
    try {
      const rows = await transport.listSkills(transport.projectRoot);
      if (seq !== skillQuerySeq || key !== skillQueryKey) return rows;
      completionSkills.set(rows);
      return rows;
    } catch {
      return [];
    }
  };

  const previewModelSwitch = async (
    modelId: string,
    reasoningEffort?: string | null,
  ): Promise<ModelPreflightResult | null> => {
    const status = threadStatusById[thread().thread_id] ?? thread().status;
    const key = `${thread().thread_id}:${status}:${modelId}:${reasoningEffort ?? ""}`;
    const seq = ++preflightSeq;
    preflightQueryKey = key;
    const response = await switchModel({
      model_id: modelId,
      reasoning_effort: reasoningEffort ?? undefined,
      dry_run: true,
    });
    if (!response) return null;
    if (seq !== preflightSeq || key !== preflightQueryKey) return null;
    const state = classifySwitchResponse(response);
    const result: ModelPreflightResult = {
      seq,
      queryKey: key,
      modelId,
      reasoningEffort: reasoningEffort ?? null,
      response,
      state,
    };
    modelPreflight.set(result);
    return result;
  };

  const requestComposerFocus = () => {
    composerFocusRequest.update((n) => n + 1);
  };

  const setKeybinding = (
    actionId: string,
    binding: string,
  ): { valid: boolean; normalized: string; reason?: string } => {
    if (!validateActionId(actionId)) {
      return { valid: false, normalized: binding, reason: `未注册的动作 ID：${actionId}` };
    }
    const validation = validateKeybinding(binding);
    if (!validation.valid) {
      return {
        valid: false,
        normalized: validation.normalized,
        reason: validation.reason ?? "键位非法",
      };
    }
    keybindings.update((rows) => {
      const index = rows.findIndex((row) => row.actionId === actionId);
      if (index < 0) {
        return [...rows, { actionId, binding: validation.normalized }];
      }
      const next = rows.slice();
      next[index] = {
        actionId,
        binding: validation.normalized,
        when: rows[index].when,
      };
      return next;
    });
    return { valid: true, normalized: validation.normalized };
  };

  const isMissingApiKey = (): boolean => {
    const catalog = models();
    if (!catalog || catalog.models.length === 0) return false;
    if (catalog.models.every((item) => !item.available)) return true;
    const active = catalog.models.find((item) => item.model_id === catalog.default_model_id);
    return active ? !active.available : false;
  };

  const setConnectionState = (state: ConnectionState) => {
    connectionState.set(state);
  };

  const isItemExpanded = (id: string): boolean => Boolean(expandedItemIds()[id]);

  const setItemExpanded = (id: string, expanded: boolean) => {
    expandedItemIds.update((map) => ({ ...map, [id]: expanded }));
    if (id.startsWith("tool:")) {
      const toolCallId = id.slice(5);
      transcript.update((rows) =>
        rows.map((item) => (item.toolCallId === toolCallId ? { ...item, expanded } : item)),
      );
    }
  };

  const toggleItemExpanded = (id: string): boolean => {
    const next = !isItemExpanded(id);
    setItemExpanded(id, next);
    return next;
  };

  const syncRichOverlay = () => {
    const api = richOverlayApi();
    if (!api) return;
    for (const surfaceId of Array.from(richOpen)) {
      const current = surfaces().find((surface) => surface.surface_id === surfaceId);
      if (!current) {
        richOpen.delete(surfaceId);
        api.close(surfaceId);
      } else {
        api.update({ surfaceId, state: current });
      }
    }
  };

  const upsertToolItem = (
    toolCallId: string,
    patch: (item: TranscriptItem) => TranscriptItem,
  ) => {
    transcript.update((rows) => {
      const index = rows.findIndex((item) => item.toolCallId === toolCallId);
      if (index < 0) {
        const base: TranscriptItem = {
          id: `tool:${toolCallId}`,
          role: "tool",
          text: "",
          toolCallId,
          status: "planned",
          expanded: false,
          loadedTail: false,
          offset: 0,
        };
        return [...rows, patch(base)];
      }
      const next = rows.slice();
      next[index] = patch({ ...rows[index] });
      return next;
    });
  };

  const maybeDequeueFollowUp = async (threadId: string): Promise<boolean> => {
    if (!threadId) return false;
    if (isReadOnly()) return false;
    if (followUpPaused()[threadId]) return false;
    if (autoDequeueInFlight.has(threadId)) return false;
    if (pendingDecisions().some((decision) => decision.thread_id === threadId)) return false;
    const status =
      threadStatusById[threadId] ??
      (thread().thread_id === threadId ? thread().status : "idle");
    if (status !== "idle") return false;
    const queue = followUpQueues()[threadId] ?? [];
    if (queue.length === 0) return false;
    const item = queue[0];
    autoDequeueInFlight.add(threadId);
    const pendingInput = beginSelfSubmission(threadId);
    setThreadStatus(threadId, "running");
    try {
      await transport.submitInput(threadId, item.content, item.idempotency_key, item.attachments);
      started.set(true);
      followUpQueues.update((queues) => {
        const current = queues[threadId] ?? [];
        if (current.length === 0 || current[0].id !== item.id) return queues;
        return { ...queues, [threadId]: current.slice(1) };
      });
      if (
        threadStatusById[threadId] === "idle" &&
        (followUpQueues()[threadId]?.length ?? 0) > 0
      ) {
        Promise.resolve().then(() => {
          void maybeDequeueFollowUp(threadId);
        });
      }
      return true;
    } catch (err) {
      cancelSelfSubmission(threadId, pendingInput);
      pushItem({
        role: "system",
        text: `Follow-up 发送失败：${errorMessage(err)}`,
        isError: true,
      });
      return false;
    } finally {
      autoDequeueInFlight.delete(threadId);
    }
  };

  const applyFact = (env: FactEnvelope) => {
    batch(() => applyFactInner(env));
  };

  const applyFactInner = (env: FactEnvelope) => {
    if (seenGlobalSeqs.has(env.global_seq)) {
      return;
    }
    seenGlobalSeqs.add(env.global_seq);
    if (env.global_seq > lastGlobalSeq()) {
      lastGlobalSeq.set(env.global_seq);
    }
    rawFacts.update((facts) => [...facts, env]);

    const p = env.payload;
    switch (p.kind) {
      case "user_input_accepted": {
        started.set(true);
        const curStatus =
          threadStatusById[env.thread_id] ??
          (thread().thread_id === env.thread_id ? thread().status : "idle");
        const selfSteer = takeSelfSubmissionSteer(env.thread_id);
        pushItem({
          role: "user",
          createdAtMs: env.created_at_ms,
          isSteer: selfSteer ?? (curStatus === "running" || p.source === "steer"),
          text: payloadText(p.content),
          source: p.source,
          attachments: p.attachments,
        });
        break;
      }
      case "turn_started":
        turnStartedAtMs = env.created_at_ms || Date.now();
        turnStartTokens = meter().total_input_tokens + meter().total_output_tokens;
        lastFailedLlmError = null;
        setThreadStatus(env.thread_id, "running");
        break;
      case "step_started":
        reasoningText.set("");
        reasoningStartedAtMs = null;
        break;
      case "llm_call_committed": {
        streamingText.set("");
        const text = payloadText(p.assistant_text);
        const finishTag =
          typeof p.finish_reason === "string"
            ? p.finish_reason
            : p.finish_reason && typeof p.finish_reason === "object"
              ? p.finish_reason.reason
              : null;
        const committedReasoning = p.reasoning ? payloadText(p.reasoning) : reasoningText();
        const reasoningDurationMs =
          reasoningStartedAtMs !== null
            ? Math.max(0, (env.created_at_ms || Date.now()) - reasoningStartedAtMs)
            : undefined;
        if (
          text.length > 0 ||
          committedReasoning.length > 0 ||
          finishTag === "length" ||
          finishTag === "content_filter"
        ) {
          pushItem({
            role: "assistant",
            createdAtMs: env.created_at_ms,
            modelId: p.model_id,
            reasoningEffort: activeReasoningEffort(),
            reasoningText: committedReasoning || undefined,
            reasoningDurationMs,
            text,
            finishReason: p.finish_reason ?? null,
          });
        }
        if (p.reasoning) {
          reasoningText.set(payloadText(p.reasoning));
        }
        reasoningStartedAtMs = null;
        break;
      }
      case "tool_call_planned":
        upsertToolItem(p.tool_call_id, (item) => {
          const args = payloadText(p.arguments);
          return {
            ...item,
            wireName: p.wire_name,
            sideEffect: p.side_effect,
            title: `调用 ${p.wire_name}`,
            argumentsText: args,
            text: args,
            status: "planned",
            isError: false,
          };
        });
        break;
      case "tool_call_completed":
        upsertToolItem(p.tool_call_id, (item) => {
          const output = payloadText(p.output);
          const casRef: CasRef | null =
            p.output.storage === "cas"
              ? {
                  blake3: p.output.blake3,
                  byte_len: p.output.byte_len,
                  preview: p.output.preview,
                  content_type: p.output.content_type,
                  truncated: p.output.truncated,
                }
              : null;
          const previewBytes = casRef ? utf8ByteLength(output) : 0;
          return {
            ...item,
            wireName: p.wire_name,
            title: `${p.wire_name} ${p.is_error ? "失败" : "完成"}`,
            outputText: output,
            text: output,
            isError: p.is_error,
            exitCode: p.exit_code ?? null,
            durationMs: p.duration_ms,
            status: "completed",
            expanded: p.is_error ? true : item.expanded,
            casRef,
            loadedTail: casRef ? item.loadedTail ?? false : false,
            // ~keep 首次续读从 preview 之后继续，避免 offset=0 重复拼接预览片段。
            offset: casRef ? Math.max(item.offset ?? 0, previewBytes) : 0,
          };
        });
        break;
      case "tool_call_aborted":
        upsertToolItem(p.tool_call_id, (item) => {
          const partial = p.partial_output ? payloadText(p.partial_output) : "";
          return {
            ...item,
            wireName: p.wire_name,
            title: `${p.wire_name} 已中止`,
            text: `原因: ${p.reason}${partial ? `\n${partial}` : ""}`,
            abortReason: p.reason,
            durationMs: p.duration_ms,
            isError: true,
            status: "aborted",
            expanded: true,
          };
        });
        break;
      case "tool_call_indeterminate":
        pushItem({
          role: "system",
          systemKind: "indeterminate",
          toolCallId: p.tool_call_id,
          text: `工具调用 ${p.tool_call_id} 状态待恢复：${p.inspect_summary}`,
          isError: true,
        });
        break;
      case "decision_requested":
        setThreadStatus(env.thread_id, "waiting_decision");
        pendingDecisions.update((list) => {
          if (list.some((decision) => decision.decision_token === p.decision_token)) {
            return list;
          }
          return [
            ...list,
            {
              decision_token: p.decision_token,
              thread_id: env.thread_id,
              tool_call_id: p.tool_call_id ?? null,
              request_fact_id: env.fact_id,
              correlation_id: env.correlation_id,
              policy_hash: p.policy_hash,
              request_kind: p.request_kind,
              request_summary: p.summary,
              status: "pending",
              expires_at_ms: p.expires_at_ms,
              created_at_ms: env.created_at_ms,
            },
          ];
        });
        syncNavFlags({ hasPendingDecision: pendingDecisions().length > 0 });
        break;
      case "decision_resolved": {
        pendingDecisions.update((list) =>
          list.filter((decision) => decision.decision_token !== p.decision_token),
        );
        syncNavFlags({ hasPendingDecision: pendingDecisions().length > 0 });
        if (pendingDecisions().length === 0) {
          setThreadStatus(env.thread_id, "running");
        }
        const actor = p.actor ? `(${p.actor})` : "";
        pushItem({
          role: "system",
          systemKind: "decision",
          text: `决策 ${p.decision_token} 已收口：${p.outcome.status}${actor}`,
        });
        if (pendingDecisions().length === 0) {
          void maybeDequeueFollowUp(env.thread_id);
        }
        break;
      }
      case "turn_completed": {
        streamingText.set("");
        reasoningText.set("");
        reasoningStartedAtMs = null;
        taskHeartbeat.set(null);
        const durationMs =
          turnStartedAtMs !== null
            ? Math.max(0, (env.created_at_ms || Date.now()) - turnStartedAtMs)
            : 0;
        const curTokens = meter().total_input_tokens + meter().total_output_tokens;
        const deltaTokens = Math.max(0, curTokens - turnStartTokens);
        const tokPart = deltaTokens > 0 ? ` · ${(deltaTokens / 1000).toFixed(1)}k tok` : "";
        const durPart = durationMs > 0 ? ` · ${(durationMs / 1000).toFixed(1)}s` : "";
        pushItem({
          role: "system",
          systemKind: "turn_summary",
          createdAtMs: env.created_at_ms,
          text: `已完成 · ${p.total_steps} 步${durPart}${tokPart}`,
          turnSummary: {
            steps: p.total_steps,
            durationMs,
            totalTokens: deltaTokens,
          },
        });
        turnStartedAtMs = null;
        setThreadStatus(env.thread_id, "idle");
        void maybeDequeueFollowUp(env.thread_id);
        break;
      }
      case "turn_cancelled": {
        streamingText.set("");
        reasoningText.set("");
        reasoningStartedAtMs = null;
        turnStartedAtMs = null;
        taskHeartbeat.set(null);
        followUpPaused.update((paused) => ({ ...paused, [env.thread_id]: true }));
        setThreadStatus(env.thread_id, "idle");
        const isProviderFatal = p.reason.startsWith("provider_fatal:");
        pushItem({
          role: "system",
          systemKind: isProviderFatal ? "error" : "cancel",
          createdAtMs: env.created_at_ms,
          isError: isProviderFatal,
          errorRetryable: isProviderFatal,
          text: isProviderFatal
            ? `模型调用失败（${p.reason.replace(/^provider_fatal:\s*/, "")}）`
            : `轮次已取消：${p.reason}`,
        });
        break;
      }
      case "checkpoint_recorded":
        break;
      case "project_rewound": {
        const invalidated = p.invalidated_verification_ids.length;
        const suffix = invalidated > 0 ? `（${invalidated} 条旧验证结果已失效）` : "";
        pushItem({
          role: "system",
          systemKind: "rewind",
          createdAtMs: env.created_at_ms,
          invalidatedVerificationCount: invalidated,
          text: `已回退项目文件至检查点 ${p.to_checkpoint_id}${suffix}`,
        });
        break;
      }
      case "budget_exhausted": {
        streamingText.set("");
        reasoningText.set("");
        reasoningStartedAtMs = null;
        turnStartedAtMs = null;
        taskHeartbeat.set(null);
        setThreadStatus(env.thread_id, "budget_exhausted");
        meter.set(p.meter);
        const reasonObj = p.reason as Record<string, unknown> | undefined;
        const maxRetries =
          reasonObj &&
          (reasonObj.kind === "max_retries_exceeded" ||
            reasonObj.reason === "max_retries_exceeded" ||
            "MaxRetriesExceeded" in reasonObj);
        if (maxRetries || lastFailedLlmError) {
          pushItem({
            role: "system",
            systemKind: "error",
            createdAtMs: env.created_at_ms,
            isError: true,
            errorRetryable: true,
            text: `模型调用失败（${lastFailedLlmError ?? "重试次数已耗尽"}）`,
          });
          lastFailedLlmError = null;
        }
        break;
      }
      case "context_epoch_opened":
        activeEpoch.set({
          epoch_id: p.epoch_id,
          thread_id: env.thread_id,
          epoch_index: p.epoch_index,
          model_id: p.model_id,
          start_seq: p.start_seq,
          end_seq: null,
          status: "active",
          rollup: p.rollup,
        });
        if (p.open_reason === "compacted") {
          transcript.update((rows) => {
            for (let index = rows.length - 1; index >= 0; index -= 1) {
              if (rows[index].role === "epoch" && rows[index].epochKind === "compacted") {
                const next = rows.slice();
                next[index] = { ...rows[index], rollup: p.rollup };
                return next;
              }
            }
            return rows;
          });
        } else if (
          p.open_reason === "tool_manifest_changed" ||
          p.open_reason === "model_or_config_switch"
        ) {
          pushItem({
            role: "epoch",
            epochKind: "handoff",
            createdAtMs: env.created_at_ms,
            epochId: p.epoch_id,
            rollup: p.rollup,
            title: `上下文已交接（${p.model_id}）`,
            text: p.rollup.goal || "模型或工具集变更，已开启干净上下文段",
          });
        }
        break;
      case "context_epoch_compacted":
        compactionLabel.set(`上下文已压缩（${p.strategy}）`);
        activeEpoch.update((epoch) => (epoch ? { ...epoch, end_seq: p.end_seq } : epoch));
        pushItem({
          role: "epoch",
          epochKind: "compacted",
          createdAtMs: env.created_at_ms,
          epochId: p.closed_epoch_id,
          title: `上下文已压缩（${p.strategy}）`,
          text: `${p.tokens_before} → ${p.tokens_after} tokens`,
        });
        break;
      case "extension_fact":
        if (p.namespace === "ui.surface") {
          const extType = typeof p.ext_type === "string" ? p.ext_type : "";
          const data = normalizeSurfacePayload(p.data as Partial<SurfacePayload>);
          if (extType === "close") {
            const surfaceId =
              data?.surface_id ??
              (typeof p.data?.surface_id === "string" ? p.data.surface_id : null);
            if (surfaceId) {
              surfaces.update((list) =>
                list.filter((surface) => surface.surface_id !== surfaceId),
              );
            }
          } else if (
            data &&
            (extType === "surface.present" || extType === "upsert" || extType === "patch")
          ) {
            surfaces.update((list) => upsertSurface(list, data));
          }
          syncRichOverlay();
        } else if (p.namespace === "context.delta" && p.ext_type === "skill_trigger") {
          const name =
            typeof p.data?.skill_name === "string"
              ? p.data.skill_name
              : typeof p.data?.name === "string"
                ? p.data.name
                : null;
          if (name) {
            const desc =
              typeof p.data?.description === "string" && p.data.description.trim()
                ? `（${p.data.description.trim()}）`
                : "";
            pushItem({
              role: "system",
              systemKind: "skill",
              skillName: name,
              text: `已加载技能 $${name}${desc}`,
            });
          }
        } else if (p.namespace === "debug.llm_trace" && p.ext_type === "call") {
          if (p.data?.ok === false && typeof p.data?.error === "string" && p.data.error.trim()) {
            lastFailedLlmError = p.data.error.trim();
          }
        } else if (p.namespace === "codemode" && p.ext_type === "execution_audit") {
          const entries = Array.isArray(p.data?.entries)
            ? (p.data.entries as NestedCallAuditEntry[])
            : null;
          if (entries && entries.length > 0) {
            transcript.update((rows) => {
              for (let index = rows.length - 1; index >= 0; index -= 1) {
                if (rows[index].role === "tool" && rows[index].wireName === "run_code") {
                  const next = rows.slice();
                  next[index] = { ...rows[index], nestedCalls: entries };
                  return next;
                }
              }
              return rows;
            });
          }
        }
        break;
      default:
        break;
    }
  };

  const applyDelta = (delta: EphemeralDelta) => {
    if (delta.kind === "assistant_text_delta" && typeof delta.delta === "string") {
      streamingText.update((text) => text + delta.delta);
      return;
    }
    if (delta.kind === "reasoning_delta" && typeof delta.delta === "string") {
      if (reasoningStartedAtMs === null) reasoningStartedAtMs = Date.now();
      reasoningText.update((text) => text + delta.delta);
      return;
    }
    if (delta.kind === "tool_output_chunk" && typeof delta.tool_call_id === "string") {
      upsertToolItem(delta.tool_call_id, (item) => {
        const nextOutput = `${item.outputText ?? ""}${delta.chunk}`;
        const prevChunks = item.outputChunks ?? [];
        const last = prevChunks[prevChunks.length - 1];
        const nextChunks =
          last && last.stream === delta.stream
            ? [...prevChunks.slice(0, -1), { stream: last.stream, text: last.text + delta.chunk }]
            : [...prevChunks, { stream: delta.stream, text: delta.chunk }];
        return {
          ...item,
          outputText: nextOutput,
          outputChunks: nextChunks,
          text: nextOutput,
          status: "running",
          title: item.title ?? "工具输出",
        };
      });
      return;
    }
    if (delta.kind === "task_heartbeat") {
      taskHeartbeat.set(delta);
      return;
    }
    if (delta.kind === "meter_updated" && delta.meter) {
      meter.set(delta.meter);
      return;
    }
    if (delta.kind === "client_presence") {
      if (delta.status === "attached") {
        const actorId = delta.client_id.includes("@")
          ? delta.client_id.split("@")[0]
          : delta.client_id;
        presences.update((list) => {
          const filtered = list.filter((entry) => entry.client_id !== delta.client_id);
          return [
            ...filtered,
            {
              client_id: delta.client_id,
              client_kind: delta.client_kind,
              actor_id: actorId,
              role: parsePresenceRole(delta.client_kind),
              thread_id: delta.thread_id,
            },
          ];
        });
      } else {
        presences.update((list) =>
          list.filter((entry) => entry.client_id !== delta.client_id),
        );
      }
    }
  };

  const applyAttached = (attached: AttachThreadResponse, resetConversation: boolean) => {
    preflightSeq += 1;
    preflightQueryKey = "";
    fileQuerySeq += 1;
    skillQuerySeq += 1;
    batch(() => {
      project.set({
        name: basename(attached.thread.project_root),
        root: attached.thread.project_root,
      });
      thread.set(attached.thread);
      rememberThreadStatus(attached.thread.thread_id, attached.thread.status);
      activeEpoch.set(attached.active_epoch ?? null);
      pendingDecisions.set(attached.pending_decisions ?? []);
      activeReasoningEffort.set(attached.active_reasoning_effort ?? null);
      meter.update((m) => ({
        ...m,
        total_input_tokens: attached.thread.total_input_tokens,
        total_output_tokens: attached.thread.total_output_tokens,
        total_cached_tokens: attached.thread.total_cached_tokens,
        total_cost_micros: attached.thread.total_cost_micros,
      }));
      if (resetConversation) {
        transcript.set([]);
        rawFacts.set([]);
        streamingText.set("");
        reasoningText.set("");
        taskHeartbeat.set(null);
        started.set(false);
        lastGlobalSeq.set(0);
        seenGlobalSeqs.clear();
        completionFiles.set([]);
        completionSkills.set([]);
        modelPreflight.set(null);
        frameTickets.set({});
        frameTicketSeq += 1;
        for (const key of Object.keys(frameTicketSeqBySurface)) {
          delete frameTicketSeqBySurface[key];
        }
      }
    });
    syncNavFlags({
      isReadOnly: principal().role === "viewer",
      isRunning: attached.thread.status === "running",
      hasPendingDecision: (attached.pending_decisions ?? []).length > 0,
    });
  };

  const streamHandlers = (threadId: string): StreamHandlers => ({
    onFact: applyFact,
    onDelta: applyDelta,
    onPresenceSnapshot: (entries) => {
      presences.set(
        entries.map((entry) => ({
          ...entry,
          thread_id: entry.thread_id ?? threadId,
        })),
      );
    },
  });

  const refreshModels = async (): Promise<ListModelsResponse | null> => {
    try {
      const response = await transport.listModels(thread().thread_id || undefined);
      batch(() => {
        models.set(response);
        activeReasoningEffort.set(response.active_reasoning_effort ?? null);
      });
      return response;
    } catch {
      return null;
    }
  };

  const refreshThreads = async (): Promise<ThreadSummary[]> => {
    try {
      const rows = await transport.listThreads(transport.projectRoot);
      threads.set(rows);
      return rows;
    } catch {
      return [];
    }
  };

  const bootstrap = async () => {
    let sessionPrincipal = await transport.getPrincipal();
    // ~keep 无头离线预览可用 Storage 注入只读主体；真实连接模式永远以服务端鉴权结果为准。
    if (transport.mode === "mock") {
      const preview = await readPreviewPrincipal();
      if (preview) sessionPrincipal = preview;
    }
    principal.set(sessionPrincipal);
    syncNavFlags({ isReadOnly: sessionPrincipal.role === "viewer" });
    if (transport.mode === "mock") {
      const previewSurfaces = await readPreviewSurfaces();
      if (previewSurfaces) surfaces.set(previewSurfaces);
    }
    const attached = await transport.attachThread(transport.projectRoot);
    applyAttached(attached, false);

    try {
      const mcp = await transport.getMcpStatus();
      mcpStatuses.set(mcp);
    } catch {
      mcpStatuses.set([]);
    }
    await refreshModels();
    await refreshThreads();

    unsubscribe?.();
    unsubscribe = await transport.subscribe(
      lastGlobalSeq(),
      attached.thread.thread_id,
      streamHandlers(attached.thread.thread_id),
    );
  };

  const submit = (text: string, attachments?: CasRef[]) => {
    const trimmed = text.trim();
    if (trimmed === "") return;
    if (isReadOnly()) return;
    // ~keep 同帧退场：首条输入提交即隐藏空态，空态本身永不落入历史流。
    started.set(true);
    const tid = thread().thread_id || "th_local_1";
    const pendingInput = beginSelfSubmission(tid);
    setThreadStatus(tid, "running");
    const key = `ui:${Date.now()}:${localCounter++}`;
    void transport.submitInput(tid, trimmed, key, attachments).catch((err) => {
      cancelSelfSubmission(tid, pendingInput);
      if (!pendingInput.steer) setThreadStatus(tid, "idle");
      pushItem({
        role: "system",
        text: `提交失败：${errorMessage(err)}`,
        isError: true,
      });
    });
  };

  const cancel = () => {
    if (isReadOnly()) return;
    const tid = thread().thread_id;
    if (!tid) return;
    followUpPaused.update((paused) => ({ ...paused, [tid]: true }));
    syncNavFlags({ isRunning: false });
    void transport.cancelTurn(tid);
  };

  const resolveDecision = (token: string, approve: boolean) => {
    if (isReadOnly()) return;
    const outcome: DecisionOutcome = approve ? { status: "approved" } : { status: "denied" };
    const actor = transport.mode === "web-ws" ? "web" : "tui";
    const key = `resolve:${token}:${actor}`;
    void transport.resolveDecision(token, outcome, actor, key);
  };

  const patchSurface = async (
    surfaceId: string,
    patch: SurfacePatchInput,
    expectedRevision?: number,
  ): Promise<SurfacePayload | null> => {
    if (isReadOnly()) return null;
    const current = surfaces().find((surface) => surface.surface_id === surfaceId);
    if (!current) return null;
    const tid = thread().thread_id;
    if (!tid) return null;
    const revision = expectedRevision ?? current.revision ?? 0;
    try {
      const updated = await transport.patchSurface(tid, surfaceId, revision, patch);
      if (updated) {
        surfaces.update((list) => upsertSurface(list, updated));
        syncRichOverlay();
      }
      return updated;
    } catch (err) {
      pushItem({
        role: "system",
        text: `Surface 更新失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const triggerSurfaceAction = (
    surface: SurfacePayload,
    action: SurfaceAction,
    pendingPatch?: SurfacePatchInput,
  ) => {
    if (isReadOnly()) return;
    const run = async () => {
      let revision = surface.revision ?? 0;
      if (pendingPatch) {
        const updated = await patchSurface(surface.surface_id, pendingPatch, revision);
        if (updated) revision = updated.revision ?? revision + 1;
      } else {
        const current = surfaces().find((item) => item.surface_id === surface.surface_id);
        if (current) revision = current.revision ?? revision;
      }
      const prompt = (action.prompt ?? action.label ?? "").trim();
      const content = `[surface:${surface.surface_id}@rev${revision}] ${prompt}`.trimEnd();
      started.set(true);
      const tid = thread().thread_id || "th_local_1";
      const pendingInput = beginSelfSubmission(tid);
      setThreadStatus(tid, "running");
      const key = `surface:${surface.surface_id}:${action.id}:${Date.now()}:${localCounter++}`;
      try {
        await transport.submitInput(tid, content, key);
      } catch (err) {
        cancelSelfSubmission(tid, pendingInput);
        if (!pendingInput.steer) setThreadStatus(tid, "idle");
        throw err;
      }
    };
    void run();
  };

  const openRichView = async (surface: SurfacePayload) => {
    const api = richOverlayApi();
    if (!api) return;
    const tid = thread().thread_id;
    if (!tid) return;
    try {
      const ticket = await transport.requestFrameTicket(tid, surface.surface_id);
      api.open({
        surfaceId: surface.surface_id,
        frameUrl: ticket.frame_url,
        title: surface.title ?? surface.kind,
        role: principal().role,
        state: surface,
        onPatch: (patch) => {
          const current = surfaces().find((item) => item.surface_id === surface.surface_id);
          if (current) void patchSurface(current.surface_id, patch, current.revision ?? 0);
        },
        onAction: (actionId, prompt) => {
          const current = surfaces().find((item) => item.surface_id === surface.surface_id);
          if (!current) return;
          const existing = (current.actions ?? []).find((action) => action.id === actionId);
          const action: SurfaceAction =
            existing ?? {
              id: actionId,
              label: prompt && prompt.trim() ? prompt : actionId,
              prompt: prompt && prompt.trim() ? prompt : actionId,
            };
          triggerSurfaceAction(current, action);
        },
        onClose: () => {
          richOpen.delete(surface.surface_id);
        },
      });
      richOpen.add(surface.surface_id);
    } catch (err) {
      pushItem({
        role: "system",
        text: `打开富视图失败：${errorMessage(err)}`,
        isError: true,
      });
    }
  };

  // ~keep 按需签发富视图链接：按 surfaceId 维护单调请求序号，旧响应晚到时不覆盖最新票证。
  const requestFrameTicket = async (
    surfaceId: string,
  ): Promise<FrameTicketRecord | null> => {
    const seq = (frameTicketSeq += 1);
    frameTicketSeqBySurface[surfaceId] = seq;
    const tid = thread().thread_id;
    if (!tid) return null;
    try {
      const response = await transport.requestFrameTicket(tid, surfaceId);
      if (frameTicketSeqBySurface[surfaceId] !== seq || thread().thread_id !== tid) {
        return null;
      }
      const issuedAtMs = Date.now();
      const record: FrameTicketRecord = {
        surfaceId,
        url: response.frame_url,
        issuedAtMs,
        expiresAtMs: issuedAtMs + FRAME_TICKET_TTL_MS,
        seq,
      };
      frameTickets.update((map) => ({ ...map, [surfaceId]: record }));
      return record;
    } catch (err) {
      if (frameTicketSeqBySurface[surfaceId] !== seq) return null;
      pushItem({
        role: "system",
        text: `签发富视图链接失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  // ~keep 按 blake3 记录请求序号：节点切换后旧分页请求晚到一律丢弃，避免回写覆盖当前 JSON。
  const readCasBlob = async (
    blake3: string,
    offset?: number,
    maxBytes?: number,
  ): Promise<ReadCasBlobResponse | null> => {
    const seq = (casReadSeqByBlake3[blake3] ?? 0) + 1;
    casReadSeqByBlake3[blake3] = seq;
    try {
      const response = await transport.readCasBlob(
        blake3,
        offset ?? 0,
        maxBytes ?? CAS_PAGE_MAX_BYTES,
      );
      if (casReadSeqByBlake3[blake3] !== seq) return null;
      return response;
    } catch (err) {
      if (casReadSeqByBlake3[blake3] !== seq) return null;
      pushItem({
        role: "system",
        text: `读取载荷分页失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const preflightModelSwitchFor = (
    modelId: string,
    model?: ModelCatalogView,
  ): ModelSwitchState => {
    const target =
      model ?? models()?.models.find((item) => item.model_id === modelId) ?? null;
    return preflightModelSwitch({
      threadStatus: threadStatusById[thread().thread_id] ?? thread().status,
      targetModel: target,
    });
  };

  const switchModel = async (
    req: Omit<SwitchModelRequest, "thread_id"> & { thread_id?: string },
  ): Promise<SwitchModelResponse | null> => {
    if (isReadOnly()) return null;
    const threadId = req.thread_id ?? thread().thread_id;
    if (!threadId) return null;
    let target = models()?.models.find((item) => item.model_id === req.model_id);
    if (!target) {
      const refreshed = await refreshModels();
      target = refreshed?.models.find((item) => item.model_id === req.model_id);
    }
    const validation = validateReasoningEffort(
      req.reasoning_effort === null ? undefined : req.reasoning_effort,
      target?.reasoning_levels ?? [],
    );
    if (!validation.ok) {
      pushItem({
        role: "system",
        text: `模型切换失败：${validation.error ?? "非法 reasoning_effort"}`,
        isError: true,
      });
      return null;
    }
    const state = preflightModelSwitchFor(req.model_id, target);
    const mode = req.mode ?? (state === "queued" ? "auto" : state);
    const request: SwitchModelRequest = {
      ...req,
      thread_id: threadId,
      mode,
      reasoning_effort: validation.value,
    };
    try {
      const response = await transport.switchModel(request);
      if (!response.dry_run) {
        activeReasoningEffort.set(response.active_reasoning_effort ?? null);
      }
      if (!response.dry_run && response.resolved_mode === "in_place") {
        const effortSuffix = response.active_reasoning_effort
          ? `effort: ${response.active_reasoning_effort}`
          : "";
        const cacheSuffix =
          response.cold_cache_est_tokens > 0
            ? `缓存重建约 ${Math.round(response.cold_cache_est_tokens / 1000)}k tok`
            : "";
        const details = [effortSuffix, cacheSuffix].filter(Boolean).join(" · ");
        pushItem({
          role: "system",
          systemKind: "info",
          createdAtMs: Date.now(),
          text: `已切换模型 → ${response.target_model_id}${details ? `（${details}）` : ""}`,
        });
      }
      return response;
    } catch (err) {
      pushItem({
        role: "system",
        text: `模型切换失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const compactEpoch = async (instructions?: string): Promise<CompactEpochResponse | null> => {
    if (isReadOnly()) return null;
    const tid = thread().thread_id;
    if (!tid) return null;
    try {
      return await transport.compactEpoch(tid, instructions);
    } catch (err) {
      pushItem({
        role: "system",
        text: `上下文压缩失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const newThread = async (
    req?: Partial<CreateThreadRequest>,
  ): Promise<AttachThreadResponse | null> => {
    if (isReadOnly()) return null;
    try {
      const created = await transport.createThread({
        project_root: req?.project_root ?? transport.projectRoot,
        ...req,
      });
      applyAttached(created, true);
      unsubscribe?.();
      unsubscribe = await transport.subscribe(
        lastGlobalSeq(),
        created.thread.thread_id,
        streamHandlers(created.thread.thread_id),
      );
      await refreshThreads();
      return created;
    } catch (err) {
      pushItem({
        role: "system",
        text: `新建线程失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const switchThread = async (threadId: string): Promise<AttachThreadResponse | null> => {
    const trimmed = threadId.trim();
    if (!trimmed) return null;
    try {
      const attached = await transport.attachThread(transport.projectRoot, undefined, trimmed);
      applyAttached(attached, true);
      unsubscribe?.();
      unsubscribe = await transport.subscribe(
        lastGlobalSeq(),
        attached.thread.thread_id,
        streamHandlers(attached.thread.thread_id),
      );
      await refreshModels();
      await refreshThreads();
      return attached;
    } catch (err) {
      pushItem({
        role: "system",
        text: `切换线程失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const followUpsFor = (threadId?: string): FollowUpItem[] =>
    followUpQueues()[threadId ?? (thread().thread_id || "th_local_1")] ?? [];

  const enqueueFollowUp = (
    threadIdOrContent: string,
    maybeContent?: string,
    attachments?: CasRef[],
  ): FollowUpItem | null => {
    let threadId = threadIdOrContent;
    let content = maybeContent;
    if (content === undefined) {
      threadId = thread().thread_id || "th_local_1";
      content = threadIdOrContent;
    }
    const trimmed = content.trim();
    if (!threadId || trimmed === "") return null;
    const id = `follow_${followUpCounter++}`;
    const item: FollowUpItem = {
      id,
      thread_id: threadId,
      content: trimmed,
      text: trimmed,
      idempotency_key: `follow:${threadId}:${id}:${Date.now()}`,
      attachments,
      created_at_ms: Date.now(),
    };
    followUpQueues.update((queues) => ({
      ...queues,
      [threadId]: [...(queues[threadId] ?? []), item],
    }));
    return item;
  };

  const editFollowUp = (
    threadIdOrItemId: string,
    itemIdOrContent: string,
    maybeContent?: string,
  ): boolean => {
    const threadId = maybeContent === undefined ? null : threadIdOrItemId;
    const itemId = maybeContent === undefined ? threadIdOrItemId : itemIdOrContent;
    const content = maybeContent === undefined ? itemIdOrContent : maybeContent;
    const trimmed = content.trim();
    if (!itemId || trimmed === "") return false;
    let found = false;
    followUpQueues.update((queues) => {
      const next: Record<string, FollowUpItem[]> = { ...queues };
      for (const [tid, list] of Object.entries(queues)) {
        if (threadId && tid !== threadId) continue;
        if (!list.some((item) => item.id === itemId)) continue;
        next[tid] = list.map((item) =>
          item.id === itemId ? { ...item, content: trimmed, text: trimmed } : item,
        );
        found = true;
      }
      return found ? next : queues;
    });
    return found;
  };

  const removeFollowUp = (threadIdOrItemId: string, maybeItemId?: string): boolean => {
    const threadId = maybeItemId === undefined ? null : threadIdOrItemId;
    const itemId = maybeItemId === undefined ? threadIdOrItemId : maybeItemId;
    let found = false;
    followUpQueues.update((queues) => {
      const next: Record<string, FollowUpItem[]> = { ...queues };
      for (const [tid, list] of Object.entries(queues)) {
        if (threadId && tid !== threadId) continue;
        if (!list.some((item) => item.id === itemId)) continue;
        next[tid] = list.filter((item) => item.id !== itemId);
        found = true;
      }
      return found ? next : queues;
    });
    return found;
  };

  const promoteFollowUp = async (
    threadIdOrItemId: string,
    maybeItemId?: string,
  ): Promise<boolean> => {
    if (isReadOnly()) return false;
    let threadId = maybeItemId === undefined ? null : threadIdOrItemId;
    const itemId = maybeItemId === undefined ? threadIdOrItemId : maybeItemId;
    let item: FollowUpItem | undefined;
    if (threadId) {
      item = (followUpQueues()[threadId] ?? []).find((row) => row.id === itemId);
    } else {
      for (const list of Object.values(followUpQueues())) {
        const found = list.find((row) => row.id === itemId);
        if (found) {
          item = found;
          threadId = found.thread_id;
          break;
        }
      }
    }
    if (!item || !threadId) return false;
    const pendingInput = beginSelfSubmission(threadId);
    setThreadStatus(threadId, "running");
    try {
      await transport.submitInput(threadId, item.content, item.idempotency_key, item.attachments);
      started.set(true);
      removeFollowUp(item.id);
      return true;
    } catch (err) {
      cancelSelfSubmission(threadId, pendingInput);
      if (!pendingInput.steer) setThreadStatus(threadId, "idle");
      pushItem({
        role: "system",
        text: `Follow-up 插队失败：${errorMessage(err)}`,
        isError: true,
      });
      return false;
    }
  };

  const resumeFollowUpQueue = async (threadId?: string): Promise<boolean> => {
    const targets = threadId ? [threadId] : Object.keys(followUpQueues());
    let sent = false;
    for (const target of targets) {
      followUpPaused.update((paused) => ({ ...paused, [target]: false }));
      if (await maybeDequeueFollowUp(target)) {
        sent = true;
      }
    }
    return sent;
  };

  const setToolExpanded = (toolCallId: string, expanded: boolean): boolean => {
    let found = false;
    transcript.update((rows) =>
      rows.map((item) => {
        if (item.toolCallId !== toolCallId) return item;
        found = true;
        return { ...item, expanded };
      }),
    );
    if (found) {
      expandedItemIds.update((map) => ({ ...map, [`tool:${toolCallId}`]: expanded }));
    }
    return found;
  };

  const toggleToolExpanded = (toolCallId: string): boolean => {
    const item = transcript().find((row) => row.toolCallId === toolCallId);
    if (!item) return false;
    setToolExpanded(toolCallId, !item.expanded);
    return true;
  };

  const readCasTail = async (
    toolCallId: string,
    maxBytes?: number,
  ): Promise<ReadCasBlobResponse | null> => {
    const item = transcript().find((row) => row.toolCallId === toolCallId);
    const blake3 = item?.casRef?.blake3;
    if (!blake3) return null;
    const cap = maxBytes ?? 16_384;
    try {
      const response = await transport.readCasBlob(blake3, undefined, cap, cap);
      transcript.update((rows) =>
        rows.map((row) => {
          if (row.toolCallId !== toolCallId) return row;
          const prefix = response.offset > 0 ? `…(已跳过前 ${response.offset} 字节)…\n` : "";
          const nextOutput = `${prefix}${response.content}`;
          return {
            ...row,
            outputText: nextOutput,
            text: nextOutput,
            loadedTail: true,
            offset: response.offset + utf8ByteLength(response.content),
            casRef: row.casRef ? { ...row.casRef, byte_len: response.byte_len } : row.casRef,
          };
        }),
      );
      return response;
    } catch (err) {
      pushItem({
        role: "system",
        text: `读取工具末尾输出失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const readCasMore = async (
    toolCallId: string,
    maxBytes?: number,
  ): Promise<ReadCasBlobResponse | null> => {
    const item = transcript().find((row) => row.toolCallId === toolCallId);
    const blake3 = item?.casRef?.blake3;
    if (!blake3) return null;
    const offset = typeof item?.offset === "number" ? item.offset : 0;
    try {
      const response = await transport.readCasBlob(blake3, offset, maxBytes);
      transcript.update((rows) =>
        rows.map((row) => {
          if (row.toolCallId !== toolCallId) return row;
          const nextOutput = `${row.outputText ?? ""}${response.content}`;
          return {
            ...row,
            outputText: nextOutput,
            text: nextOutput,
            loadedTail: true,
            offset: response.offset + utf8ByteLength(response.content),
            casRef: row.casRef ? { ...row.casRef, byte_len: response.byte_len } : row.casRef,
          };
        }),
      );
      return response;
    } catch (err) {
      pushItem({
        role: "system",
        text: `读取工具输出分页失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const renderMermaid = async (
    source: string,
    width: number,
    cacheKey?: string,
  ): Promise<string[] | null> => {
    if (cacheKey) {
      mermaidBlocks.update((blocks) => ({
        ...blocks,
        [cacheKey]: { source, width, status: "loading", lines: null },
      }));
    }
    let lines: string[] | null = null;
    try {
      lines = await transport.renderMermaid(source, width);
    } catch {
      lines = null;
    }
    if (cacheKey) {
      mermaidBlocks.update((blocks) => {
        const latest = blocks[cacheKey];
        if (latest && (latest.source !== source || latest.width !== width)) {
          return blocks;
        }
        return {
          ...blocks,
          [cacheKey]: {
            source,
            width,
            status: lines && lines.length > 0 ? "ready" : "fallback",
            lines: lines && lines.length > 0 ? lines : null,
          },
        };
      });
    }
    return lines;
  };

  const openLightbox = (id: string, src: string, label: string) => {
    lightbox.set({ id, src, label, zoom: 1 });
    dispatchNav({ type: "OPEN_OVERLAY", kind: "imageLightbox" });
  };

  const closeLightbox = () => {
    lightbox.set(null);
    if (nav().overlay === "imageLightbox") {
      dispatchNav({ type: "CLOSE_OVERLAY" });
    }
  };

  const setLightboxZoom = (zoom: number) => {
    const current = lightbox();
    if (!current) return;
    const clamped = Math.min(2, Math.max(0.5, Math.round(zoom * 100) / 100));
    lightbox.set({ ...current, zoom: clamped });
  };

  const zoomLightbox = (delta: number) => {
    const current = lightbox();
    if (!current) return;
    setLightboxZoom(current.zoom + delta);
  };

  const dismissToast = (id: string) => {
    const timer = toastTimers.get(id);
    if (timer !== undefined) {
      clearTimeout(timer);
      toastTimers.delete(id);
    }
    toasts.update((items) => items.filter((item) => item.id !== id));
    if (toasts().length === 0 && nav().toast === "visible") {
      dispatchNav({ type: "TOAST_TIMEOUT" });
    }
  };

  const pushToast = (
    message: string,
    variant: ToastVariant = "info",
    durationMs = 2500,
  ): string => {
    const id = `toast_${toastCounter++}`;
    toasts.update((items) => [
      ...items.slice(-2),
      { id, message, variant, created_at_ms: Date.now() },
    ]);
    if (nav().toast !== "visible") {
      dispatchNav({ type: "PUSH_TOAST" });
    }
    if (durationMs > 0) {
      const timer = setTimeout(() => {
        toastTimers.delete(id);
        toasts.update((items) => items.filter((item) => item.id !== id));
        if (toasts().length === 0 && nav().toast === "visible") {
          dispatchNav({ type: "TOAST_TIMEOUT" });
        }
      }, durationMs);
      toastTimers.set(id, timer);
    }
    return id;
  };

  const setThemeMode = (mode: ThemeMode) => {
    if (mode === "system" || mode === "light" || mode === "dark") {
      themeMode.set(mode);
    }
  };

  const setInspectTab = (tab: InspectTab) => {
    if (tab === "traceAndDiff" || tab === "payloadViewer" || tab === "compare") {
      dispatchNav({ type: "SWITCH_INSPECT_TAB", tab });
    }
  };

  const toggleDock = (side: "left" | "right") => {
    dispatchNav({ type: "TOGGLE_DOCK", edge: side });
  };

  const setDockWidget = (side: "left" | "right", widget: string) => {
    if (!widget) return;
    dispatchNav({ type: "SET_DOCK_WIDGET", edge: side, widget });
  };

  const swapDocks = () => {
    dispatchNav({ type: "SWAP_DOCKS" });
  };

  const dispose = () => {
    unsubscribe?.();
    unsubscribe = null;
    const api = richOverlayApi();
    if (api) {
      for (const surfaceId of Array.from(richOpen)) {
        api.close(surfaceId);
      }
    }
    richOpen.clear();
    autoDequeueInFlight.clear();
    for (const timer of toastTimers.values()) clearTimeout(timer);
    toastTimers.clear();
  };

  return {
    transport,
    project,
    thread,
    threads,
    activeEpoch,
    pendingDecisions,
    mcpStatuses,
    principal,
    presences,
    meter,
    transcript,
    rawFacts,
    streamingText,
    reasoningText,
    taskHeartbeat,
    surfaces,
    started,
    compactionLabel,
    lastGlobalSeq,
    models,
    activeReasoningEffort,
    followUpQueues,
    followUpPaused,
    nav,
    inspectTab,
    docks,
    toasts,
    frameTickets,
    themeMode,
    expandedItemIds,
    connectionState,
    lightbox,
    mermaidBlocks,
    composerDraft,
    composerAttachments,
    composerPasteChips,
    composerHistory,
    composerFocusRequest,
    completionFiles,
    completionSkills,
    modelPreflight,
    keybindings,
    bootstrap,
    dispatchNav,
    isReadOnly,
    isMissingApiKey,
    setConnectionState,
    isItemExpanded,
    setItemExpanded,
    toggleItemExpanded,
    submit,
    cancel,
    resolveDecision,
    patchSurface,
    triggerSurfaceAction,
    openRichView,
    requestFrameTicket,
    readCasBlob,
    applyFact,
    applyDelta,
    dispose,
    refreshModels,
    refreshThreads,
    preflightModelSwitch: preflightModelSwitchFor,
    switchModel,
    compactEpoch,
    newThread,
    switchThread,
    followUpsFor,
    enqueueFollowUp,
    editFollowUp,
    removeFollowUp,
    promoteFollowUp,
    resumeFollowUpQueue,
    setToolExpanded,
    toggleToolExpanded,
    readCasTail,
    readCasMore,
    renderMermaid,
    openLightbox,
    closeLightbox,
    setLightboxZoom,
    zoomLightbox,
    setInspectTab,
    toggleDock,
    setDockWidget,
    swapDocks,
    pushToast,
    dismissToast,
    setThemeMode,
    setComposerDraft,
    clearComposerDraft,
    pushComposerHistory,
    addComposerAttachment,
    removeComposerAttachment,
    addComposerPasteChip,
    toggleComposerPasteChip,
    removeComposerPasteChip,
    putCasBlob,
    listProjectFiles,
    listSkills,
    previewModelSwitch,
    requestComposerFocus,
    setKeybinding,
  };
}
