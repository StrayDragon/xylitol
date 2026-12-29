// ~keep
// 实例级响应式前端状态仓库：严格消费 FactEnvelope + EphemeralDelta，带 Watermark 去重水位。

import { batch, platform, setColorScheme, Storage, signal, type Signal } from "nsh";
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
  localMediaContentType,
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
  type RecoveryResolution,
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
  appendBoundedOutputStreamChunk,
  boundToolOutputWindow,
  classifySwitchResponse,
  preflightModelSwitch,
  unwrapToolOutput,
  upsertSurface,
  validateReasoningEffort,
  type ModelSwitchPreflightInput,
  type ModelSwitchState,
  type OutputStreamChunk,
  type ReasoningEffortValidation,
  type UnwrappedToolOutput,
} from "./store/factReducer";
import {
  appendFollowUp,
  blockedThreadMessage,
  editFollowUpInQueues,
  firstFollowUp,
  isBlockedThreadStatus,
  removeFollowUpFromQueues,
  type FollowUpItem,
} from "./store/followUp";
import {
  MERMAID_CACHE_LIMIT,
  pruneMermaidBlocks,
  type MermaidRenderState,
} from "./store/mediaAndMermaid";
import {
  isPastReplayTarget,
  isReplayComplete,
  isReplayingFact,
  isStaleAttach,
} from "./store/sessionSync";
import {
  loadPersistedDockLayout,
  savePersistedDockLayout,
} from "./store/dockPersistence";
import {
  compactionEventSummary,
  compactionMetadataFromRollup,
  type CompactionAudit,
} from "./compaction";
import {
  mermaidBaseKey,
  mermaidRenderKey,
  mermaidSourceHash,
  type MermaidChannel,
} from "./mermaidDocument";
import {
  createUiNavigationMachine,
  isSameNavigationState,
  projectNavigationSnapshot,
  canShowDocks,
  type DockEdge,
  type DockLayoutCommand,
  type DockPaneKey,
  type DockViewMenuState,
  type DocksState,
  type InspectTab,
  type TransitionResult,
  type UiNavigationEffect,
  type UiNavigationEvent,
  type UiNavigationState,
} from "./navigation";
import {
  docksEqual,
  dockWidthRatioForCols,
  isDockViewId,
  nextSplitCandidate,
  otherDockEdge,
  paneIndexForKey,
  resolveDockWidths,
  type ResolvedDockWidths,
} from "./dockLayout";
import {
  defaultKeymapBindings,
  getAction,
  validateActionId,
  validateKeybinding,
  type KeymapBinding,
} from "./keymap";
import { mountPureMachine } from "./state/machine";

export type {
  DockViewMenuState,
  DocksState,
  InspectTab,
  UiNavigationEvent,
  UiNavigationState,
} from "./navigation";
export {
  appendBoundedOutputStreamChunk,
  boundOutputStreamChunks,
  boundToolOutputWindow,
  classifySwitchResponse,
  preflightModelSwitch,
  TOOL_OUTPUT_WINDOW_MAX_BYTES,
  TOOL_OUTPUT_WINDOW_MAX_CHUNKS,
  TOOL_OUTPUT_WINDOW_MAX_LINES,
  TOOL_PREVIEW_MAX_CHARS,
  TOOL_PREVIEW_MAX_LINES,
  unwrapToolOutput,
  upsertSurface,
  validateReasoningEffort,
} from "./store/factReducer";
export type {
  ModelSwitchPreflightInput,
  ModelSwitchState,
  ReasoningEffortValidation,
  UnwrappedToolOutput,
} from "./store/factReducer";
export type { OutputStreamChunk } from "./store/factReducer";
export type { FollowUpItem } from "./store/followUp";
export type { MermaidRenderState } from "./store/mediaAndMermaid";

export type ThemeMode = "system" | "light" | "dark";

export type ToastVariant = "info" | "success" | "warning" | "error";

export interface ToastItem {
  id: string;
  message: string;
  variant: ToastVariant;
  created_at_ms: number;
}

export interface LightboxState {
  id: string;
  src: string;
  label: string;
  zoom: number;
}

export type FocusZone = "composer" | "transcript";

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
  readonly compactionAudit: Signal<CompactionAudit | null>;
  readonly compactionAuditRef: Signal<string | null>;
  readonly compactionAuditError: Signal<string | null>;
  readonly lastGlobalSeq: Signal<number>;
  readonly models: Signal<ListModelsResponse | null>;
  readonly activeReasoningEffort: Signal<string | null>;
  readonly followUpQueues: Signal<Record<string, FollowUpItem[]>>;
  readonly followUpPaused: Signal<Record<string, boolean>>;
  readonly nav: () => UiNavigationState;
  readonly inspectTab: Signal<InspectTab>;
  readonly docks: Signal<DocksState>;
  readonly dockViewMenu: Signal<DockViewMenuState | null>;
  readonly activeDock: Signal<DockEdge>;
  readonly viewportCols: Signal<number>;
  readonly toasts: Signal<ToastItem[]>;
  readonly frameTickets: Signal<Record<string, FrameTicketRecord>>;
  readonly themeMode: Signal<ThemeMode>;
  readonly expandedItemIds: Signal<Record<string, boolean>>;
  readonly connectionState: Signal<ConnectionState>;
  readonly lightbox: Signal<LightboxState | null>;
  readonly mermaidBlocks: Signal<Record<string, MermaidRenderState>>;
  readonly mermaidLatestReady: Signal<Record<string, string>>;
  readonly composerDraft: Signal<string>;
  readonly composerAttachments: Signal<CasRef[]>;
  readonly composerPasteChips: Signal<PasteChip[]>;
  readonly composerHistory: Signal<string[]>;
  readonly composerFocusRequest: Signal<number>;
  readonly transcriptFocusRequest: Signal<number>;
  readonly focusZone: Signal<FocusZone>;
  readonly composerGeneration: Signal<number>;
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
  submit(text: string, attachments?: CasRef[]): Promise<boolean>;
  cancel(): void;
  resolveDecision(token: string, approve: boolean): void;
  resolveRecoveryDecision(token: string, resolution: RecoveryResolution): void;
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
  loadCompactionAudit(auditRef?: string | null): Promise<void>;
  openCompactionInspect(auditRef?: string | null): Promise<void>;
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
    channel?: MermaidChannel,
  ): Promise<MermaidRenderState | null>;
  openLightbox(id: string, src: string, label: string): void;
  closeLightbox(): void;
  setLightboxZoom(zoom: number): void;
  zoomLightbox(delta: number): void;
  setInspectTab(tab: InspectTab): void;
  dockWidths(): ResolvedDockWidths;
  toggleDock(side: DockEdge): void;
  closeDock(side: DockEdge): void;
  openDockView(widgetId: string, edge: DockEdge): void;
  switchDockView(edge: DockEdge, widget: string, pane?: DockPaneKey | number): void;
  moveDockView(fromEdge: DockEdge, view?: string): void;
  splitDockPane(edge: DockEdge, view?: string): void;
  mergeDockPane(edge: DockEdge): void;
  setSplitRatio(edge: DockEdge, ratio: number): void;
  setDockWidth(side: DockEdge, cols: number): void;
  dispatchDockCommand(command: DockLayoutCommand): void;
  openDockViewMenu(edge: DockEdge, pane?: DockPaneKey | number): void;
  closeDockViewMenu(): void;
  pushToast(message: string, variant?: ToastVariant, durationMs?: number): string;
  dismissToast(id: string): void;
  setThemeMode(mode: ThemeMode): void;
  setComposerDraft(text: string): void;
  clearComposerDraft(): void;
  pushComposerHistory(text: string): void;
  addComposerAttachment(ref: CasRef): void;
  addComposerAttachmentFor(ref: CasRef, threadId: string, generation: number): boolean;
  removeComposerAttachment(blake3: string): void;
  addComposerPasteChip(text: string): void;
  toggleComposerPasteChip(id: string): void;
  removeComposerPasteChip(id: string): void;
  putCasBlob(req: PutCasBlobRequest): Promise<CasRef | null>;
  attachLocalFile(
    path: string,
    threadId: string,
    generation: number,
  ): Promise<CasRef | null>;
  listProjectFiles(query?: string): Promise<ProjectFileEntry[]>;
  listSkills(): Promise<SkillSummary[]>;
  previewModelSwitch(
    modelId: string,
    reasoningEffort?: string | null,
  ): Promise<ModelPreflightResult | null>;
  requestComposerFocus(): void;
  requestTranscriptFocus(): void;
  setFocusZone(zone: FocusZone): void;
  setKeybinding(
    actionId: string,
    binding: string,
  ): { valid: boolean; normalized: string; reason?: string };
  toggleLatestToolFold(): boolean;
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

function base64DecodedByteLength(value: string): number {
  const length = /\s/.test(value) ? value.replace(/\s+/g, "").length : value.length;
  if (length === 0) return 0;
  let padding = 0;
  if (value.endsWith("==")) padding = 2;
  else if (value.endsWith("=")) padding = 1;
  return Math.floor((length * 3) / 4) - padding;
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
  const compactionAudit = signal<CompactionAudit | null>(null);
  const compactionAuditRef = signal<string | null>(null);
  const compactionAuditError = signal<string | null>(null);
  let compactionAuditSeq = 0;
  const lastGlobalSeq = signal(0);
  const models = signal<ListModelsResponse | null>(null);
  const activeReasoningEffort = signal<string | null>(null);
  const followUpQueues = signal<Record<string, FollowUpItem[]>>({});
  const followUpPaused = signal<Record<string, boolean>>({});
  // ~keep 顶栏形态与 Toast 避让由 surface + scene 推导；surface 来自实际运行目标，状态机保持纯函数。
  const navMachine = mountPureMachine(
    createUiNavigationMachine({
      surface: platform.idiom === "terminal" ? "tui" : "webApp",
    }),
    {
      project: projectNavigationSnapshot,
      isSameState: isSameNavigationState,
    },
  );
  const nav = navMachine.state;
  const inspectTab = signal<InspectTab>("traceAndDiff");
  // ~keep docks 只镜像导航状态机 context，Dock 归属与打开意图仅保存在状态机上下文。
  const docks = signal<DocksState>(nav().context.docks);
  const dockViewMenu = signal<DockViewMenuState | null>(null);
  const activeDock = signal<DockEdge>("left");
  const viewportCols = signal<number>(nav().context.viewportCols);
  const toasts = signal<ToastItem[]>([]);
  const frameTickets = signal<Record<string, FrameTicketRecord>>({});
  const themeMode = signal<ThemeMode>("system");
  const expandedItemIds = signal<Record<string, boolean>>({});
  const connectionState = signal<ConnectionState>("connected");
  const lightbox = signal<LightboxState | null>(null);
  const mermaidBlocks = signal<Record<string, MermaidRenderState>>({});
  // ~keep 最近一次就绪的渲染键：宽度变化时保留旧图，直到新宽度结果到达，避免对话流塌陷与跳动。
  const mermaidLatestReady = signal<Record<string, string>>({});
  let mermaidGeneration = 0;
  const mermaidInFlight = new Map<string, Promise<MermaidRenderState | null>>();
  const composerDraft = signal("");
  const composerAttachments = signal<CasRef[]>([]);
  const composerPasteChips = signal<PasteChip[]>([]);
  const composerHistory = signal<string[]>([]);
  const composerFocusRequest = signal(0);
  const transcriptFocusRequest = signal(0);
  const focusZone = signal<FocusZone>("composer");
  const composerGeneration = signal(0);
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
  const submittingFollowUpIds = new Set<string>();
  const toastTimers = new Map<string, ReturnType<typeof setTimeout>>();
  const localAttachmentCache = new Map<string, CasRef>();
  const localAttachmentInflight = new Map<string, Promise<CasRef | null>>();
  const threadStatusById: Record<string, ThreadStatus> = {};
  let replayTargetThreadSeq = 0;
  let replayAuthoritativeStatus: ThreadStatus | null = null;
  let attachSeq = 0;
  let dockLayoutTouched = false;
  let restoringDocks = false;
  let dockLayoutRestorePromise: Promise<void> | null = null;
  let reasoningStartedAtMs: number | null = null;
  let turnStartedAtMs: number | null = null;
  let turnStartTokens = 0;
  let lastFailedLlmError: string | null = null;
  let disposed = false;
  let activeThreadHint: string | null = null;
  let connectionRetryTimer: ReturnType<typeof setTimeout> | null = null;
  let connectionRetryAttempt = 0;
  let connectionErrorShown = false;
  let turnUsageTokens = 0;
  const debugTraceByStep: Record<string, { effort: string | null; durationMs?: number }> = {};
  const casToolReadSeqByTool: Record<string, number> = {};
  const cancellingThreads = new Set<string>();
  const dropIncomingDeltasThreads = new Set<string>();
  const cancelRequestSeqByThread: Record<string, number> = {};

  const notifyConnectionError = (message: string) => {
    if (connectionErrorShown) return;
    connectionErrorShown = true;
    pushItem({
      role: "system",
      systemKind: "error",
      isError: true,
      errorRetryable: true,
      text: `连接失败：${message}`,
    });
  };

  const clearConnectionRetry = () => {
    if (connectionRetryTimer) {
      clearTimeout(connectionRetryTimer);
      connectionRetryTimer = null;
    }
    connectionRetryAttempt = 0;
  };

  const scheduleConnectionRetry = () => {
    if (disposed || connectionRetryTimer) return;
    if (transport.mode === "mock") return;
    const delay = Math.min(5_000, 300 * 2 ** Math.min(connectionRetryAttempt, 4));
    connectionRetryAttempt += 1;
    connectionRetryTimer = setTimeout(() => {
      connectionRetryTimer = null;
      if (disposed) return;
      void bootstrap().catch(() => {
        scheduleConnectionRetry();
      });
    }, delay);
  };

  const handleConnectionState = (state: ConnectionState) => {
    if (disposed) return;
    connectionState.set(state);
    if (state === "connected") {
      clearConnectionRetry();
      connectionErrorShown = false;
      return;
    }
    // ~keep NshHostTransport 由 store 触发重附着；WebSocketTransport 自身负责断线重订阅，避免双重订阅。
    if (transport.mode === "nsh-host") scheduleConnectionRetry();
  };

  const dispatchNav = (event: UiNavigationEvent): TransitionResult => {
    const prevOverlay = nav().overlay;
    const prevToast = nav().toast;
    const prevDocks = nav().context.docks;
    const res = navMachine.dispatch(event);
    const effects = res.effects.filter(
      (e): e is UiNavigationEffect => e === "cancel_turn_and_pause_queue",
    );
    if (res.changed) {
      batch(() => {
        inspectTab.set(res.state.context.inspectTab);
        docks.set(res.state.context.docks);
        viewportCols.set(res.state.context.viewportCols);
        dockViewMenu.set(res.state.context.dockViewMenu);
      });
    }
    if (
      !restoringDocks &&
      res.changed &&
      !docksEqual(prevDocks, res.state.context.docks)
    ) {
      dockLayoutTouched = true;
      if (platform.idiom !== "terminal") {
        void savePersistedDockLayout(res.state.context.docks);
      }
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
      if (effect === "cancel_turn_and_pause_queue") cancel();
    }
    if (prevOverlay !== "none" && res.state.overlay === "none") {
      composerFocusRequest.update((n) => n + 1);
    }
    return { state: res.state, effects, changed: res.changed };
  };

  const restorePersistedDockLayout = (): Promise<void> => {
    if (!dockLayoutRestorePromise) {
      dockLayoutRestorePromise = (async () => {
        if (platform.idiom === "terminal" || disposed) return;
        const restored = await loadPersistedDockLayout();
        if (disposed || !restored || dockLayoutTouched) return;
        restoringDocks = true;
        dispatchNav({ type: "RESTORE_DOCKS", docks: restored });
        restoringDocks = false;
      })();
    }
    return dockLayoutRestorePromise;
  };

  const syncNavFlags = (patch: {
    isReadOnly?: boolean;
    isRunning?: boolean;
    cancelling?: boolean;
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

  const clearCancellingFlag = (threadId: string) => {
    if (!threadId) return;
    cancellingThreads.delete(threadId);
    if (thread().thread_id === threadId) {
      syncNavFlags({ cancelling: false });
    }
  };

  const resetBudgetExhaustedStatus = (threadId: string) => {
    if (!threadId) return;
    const current =
      threadStatusById[threadId] ??
      (thread().thread_id === threadId ? thread().status : "idle");
    if (current === "budget_exhausted") {
      setThreadStatus(threadId, "idle");
      clearCancellingFlag(threadId);
    }
  };

  // ~keep 乐观 running 会让首个 user_input_accepted 误判为 steer；按提交顺序记录本次提交前是否已在运行。
  interface PendingSelfInput {
    steer: boolean;
    idempotencyKey: string;
    previousStatus: ThreadStatus;
  }
  const pendingSelfInputs: Record<string, PendingSelfInput[]> = {};
  const beginSelfSubmission = (threadId: string, idempotencyKey: string): PendingSelfInput => {
    const status =
      threadStatusById[threadId] ??
      (thread().thread_id === threadId ? thread().status : "idle");
    const entry: PendingSelfInput = {
      steer: status === "running",
      idempotencyKey,
      previousStatus: status,
    };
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
  const takeSelfSubmission = (
    threadId: string,
    idempotencyKey?: string | null,
  ): PendingSelfInput | null => {
    const list = pendingSelfInputs[threadId];
    if (!list || list.length === 0) return null;
    if (idempotencyKey) {
      const index = list.findIndex((entry) => entry.idempotencyKey === idempotencyKey);
      if (index < 0) return null;
      const [entry] = list.splice(index, 1);
      if (list.length === 0) delete pendingSelfInputs[threadId];
      return entry;
    }
    const entry = list.shift()!;
    if (list.length === 0) delete pendingSelfInputs[threadId];
    return entry;
  };
  const clearPendingSelfInputs = (threadId: string) => {
    delete pendingSelfInputs[threadId];
  };

  const pushItem = (item: Omit<TranscriptItem, "id">): string => {
    const id = `item_${localCounter++}`;
    transcript.update((rows) => [...rows, { ...item, id }]);
    return id;
  };

  const isReadOnly = () => principal().role === "viewer";

  const setComposerDraft = (text: string) => {
    composerDraft.set(text);
  };

  const clearComposerDraft = () => {
    batch(() => {
      composerDraft.set("");
      composerAttachments.set([]);
      composerPasteChips.set([]);
      composerGeneration.update((n) => n + 1);
      localAttachmentCache.clear();
    });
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
  };
  const addComposerAttachmentFor = (
    ref: CasRef,
    threadId: string,
    generation: number,
  ): boolean => {
    if (
      !threadId ||
      thread().thread_id !== threadId ||
      composerGeneration() !== generation
    ) {
      return false;
    }
    addComposerAttachment(ref);
    return true;
  };

  const removeComposerAttachment = (blake3: string) => {
    composerAttachments.update((rows) => rows.filter((item) => item.blake3 !== blake3));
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
  };

  const toggleComposerPasteChip = (id: string) => {
    composerPasteChips.update((rows) =>
      rows.map((chip) => (chip.id === id ? { ...chip, expanded: !chip.expanded } : chip)),
    );
  };

  const removeComposerPasteChip = (id: string) => {
    composerPasteChips.update((rows) => rows.filter((chip) => chip.id !== id));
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

  const uploadLocalMedia = async (path: string): Promise<CasRef | null> => {
    const contentType = localMediaContentType(path);
    if (!contentType) return null;
    if (isReadOnly()) {
      pushToast("只读模式无法上传附件", "error");
      return null;
    }
    if (transport.mode === "web-ws") {
      pushToast("Web 端不支持本地文件路径，请直接粘贴图片", "info");
      return null;
    }
    const cached = localAttachmentCache.get(path);
    if (cached) return cached;
    const pending = localAttachmentInflight.get(path);
    if (pending) return pending;
    const task = (async (): Promise<CasRef | null> => {
      try {
        const response = await transport.putCasBlob({
          local_path: path,
          content_type: contentType,
          filename: basename(path),
        });
        localAttachmentCache.set(path, response.cas_ref);
        return response.cas_ref;
      } catch (err) {
        pushToast(`本地附件读取失败：${errorMessage(err)}`, "error");
        return null;
      } finally {
        localAttachmentInflight.delete(path);
      }
    })();
    localAttachmentInflight.set(path, task);
    return task;
  };

  const attachLocalFile = async (
    path: string,
    threadId: string,
    generation: number,
  ): Promise<CasRef | null> => {
    const ref = await uploadLocalMedia(path);
    if (!ref) return null;
    if (!addComposerAttachmentFor(ref, threadId, generation)) {
      pushToast("附件上传完成时草稿已变更，请重新选择", "warning");
      return null;
    }
    return ref;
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
    focusZone.set("composer");
    composerFocusRequest.update((n) => n + 1);
  };

  const requestTranscriptFocus = () => {
    focusZone.set("transcript");
    transcriptFocusRequest.update((n) => n + 1);
  };

  const setFocusZone = (zone: FocusZone) => {
    focusZone.set(zone);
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
      const existing = rows.find((row) => row.actionId === actionId);
      const action = getAction(actionId);
      // ~keep 单动作只保留新主键位；同步移除旧的副绑定，避免旧键继续触发同一动作。
      const filtered = rows.filter((row) => row.actionId !== actionId);
      return [
        ...filtered,
        {
          actionId,
          binding: validation.normalized,
          when:
            existing?.when ??
            (action?.dispatch === "composer_always" ? "always" : undefined),
        },
      ];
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
    const item = firstFollowUp(followUpQueues(), threadId);
    if (!item) return false;
    // ~keep 与 promoteFollowUp 共用同一互斥集合，避免自动出队与立即插队并发重复提交同一条。
    if (submittingFollowUpIds.has(item.id)) return false;
    autoDequeueInFlight.add(threadId);
    submittingFollowUpIds.add(item.id);
    const pendingInput = beginSelfSubmission(threadId, item.idempotency_key);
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
      setThreadStatus(threadId, pendingInput.previousStatus);
      pushItem({
        role: "system",
        text: `Follow-up 发送失败：${errorMessage(err)}`,
        isError: true,
      });
      return false;
    } finally {
      submittingFollowUpIds.delete(item.id);
      autoDequeueInFlight.delete(threadId);
    }
  };

  const applyFact = (env: FactEnvelope) => {
    batch(() => applyFactInner(env));
  };

  const applyFactInner = (env: FactEnvelope) => {
    // ~keep 线程切换后旧订阅残留或串线程事实一律丢弃，避免跨线程污染对话与仪表。
    if (!thread().thread_id || env.thread_id !== thread().thread_id) return;
    if (seenGlobalSeqs.has(env.global_seq)) {
      return;
    }
    seenGlobalSeqs.add(env.global_seq);
    if (env.global_seq > lastGlobalSeq()) {
      lastGlobalSeq.set(env.global_seq);
    }
    // ~keep 实时事实越过回放目标说明历史已追平，直接解除回放态，避免用旧权威状态覆盖实时状态。
    if (isPastReplayTarget(replayTargetThreadSeq, env.thread_seq)) {
      replayTargetThreadSeq = 0;
      replayAuthoritativeStatus = null;
    }
    // ~keep 切换线程从 0 回放历史事实时，禁止历史状态与 Follow-up 副作用覆盖当前真实状态。
    const isReplaying = isReplayingFact(replayTargetThreadSeq, env.thread_seq);
    rawFacts.update((facts) => [...facts, env]);

    const p = env.payload;
    switch (p.kind) {
      case "user_input_accepted": {
        started.set(true);
        dropIncomingDeltasThreads.delete(env.thread_id);
        const curStatus =
          threadStatusById[env.thread_id] ??
          (thread().thread_id === env.thread_id ? thread().status : "idle");
        const selfInput = takeSelfSubmission(env.thread_id, env.idempotency_key);
        pushItem({
          role: "user",
          createdAtMs: env.created_at_ms,
          isSteer:
            selfInput?.steer ?? (curStatus === "running" || p.source === "steer"),
          text: payloadText(p.content),
          source: p.source,
          attachments: p.attachments,
        });
        break;
      }
      case "turn_started":
        dropIncomingDeltasThreads.delete(env.thread_id);
        clearCancellingFlag(env.thread_id);
        turnStartedAtMs = env.created_at_ms || Date.now();
        turnStartTokens = meter().total_input_tokens + meter().total_output_tokens;
        turnUsageTokens = 0;
        lastFailedLlmError = null;
        if (!isReplaying) setThreadStatus(env.thread_id, "running");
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
        const traceKey = `${env.thread_id}:${p.epoch_id ?? activeEpoch()?.epoch_id ?? ""}:${p.step_index ?? ""}`;
        const trace = debugTraceByStep[traceKey];
        const reasoningDurationMs =
          trace?.durationMs ??
          (reasoningStartedAtMs !== null
            ? Math.max(0, (env.created_at_ms || Date.now()) - reasoningStartedAtMs)
            : undefined);
        const reasoningEffort =
          typeof p.reasoning_effort === "string"
            ? p.reasoning_effort
            : (trace?.effort ?? null);
        const usage = p.usage as Record<string, unknown> | null | undefined;
        const usageNumber = (key: string): number => {
          const value = usage?.[key];
          return typeof value === "number" && Number.isFinite(value) ? value : 0;
        };
        const turnTokens =
          usageNumber("input_tokens") +
          usageNumber("output_tokens") +
          usageNumber("cache_read_tokens") +
          usageNumber("cache_write_tokens");
        if (turnTokens > 0) {
          turnUsageTokens += turnTokens;
          meter.update((m) => ({
            ...m,
            active_context_tokens_est: Math.max(
              m.active_context_tokens_est,
              usageNumber("input_tokens") + usageNumber("output_tokens"),
            ),
          }));
        }
        let committedItemId: string | null = null;
        if (
          text.length > 0 ||
          committedReasoning.length > 0 ||
          finishTag === "length" ||
          finishTag === "content_filter"
        ) {
          committedItemId = pushItem({
            role: "assistant",
            createdAtMs: env.created_at_ms,
            modelId: p.model_id,
            reasoningEffort,
            reasoningText: committedReasoning || undefined,
            reasoningDurationMs,
            text,
            finishReason: p.finish_reason ?? null,
          });
        }
        // ~keep 实时「思考中」提交落地时继承折叠态，并清理 stream:live 键避免污染后续轮次。
        if (committedItemId) {
          const liveKey = "reasoning:stream:live";
          if (Object.prototype.hasOwnProperty.call(expandedItemIds(), liveKey)) {
            const wasExpanded = Boolean(expandedItemIds()[liveKey]);
            expandedItemIds.update((map) => {
              const next = { ...map };
              delete next[liveKey];
              next[`reasoning:${committedItemId}`] = wasExpanded;
              return next;
            });
          }
        }
        // ~keep 推理一旦提交即归入已提交助手行，清空实时态，避免悬挂在工具/恢复行之后重复展示。
        reasoningText.set("");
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
          const output = unwrapToolOutput(payloadText(p.output));
          const explicitCasRef: CasRef | null =
            p.output.storage === "cas"
              ? {
                  blake3: p.output.blake3,
                  byte_len: p.output.byte_len,
                  preview: p.output.preview,
                  content_type: p.output.content_type,
                  truncated: p.output.truncated,
                }
              : null;
          const casRef: CasRef | null = explicitCasRef ?? output.casRef ?? null;
          const previewBytes = casRef ? utf8ByteLength(output.text) : 0;
          return {
            ...item,
            wireName: p.wire_name,
            title: `${p.wire_name} ${p.is_error ? "失败" : "完成"}`,
            outputText: output.text,
            text: output.text,
            isError: p.is_error,
            exitCode: p.exit_code ?? output.exitCode ?? null,
            durationMs: p.duration_ms,
            status: "completed",
            expanded: p.is_error ? true : item.expanded,
            casRef,
            outputChunks: [],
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
            outputChunks: [],
            expanded: true,
          };
        });
        break;
      case "tool_call_indeterminate":
        pushItem({
          role: "system",
          systemKind: "indeterminate",
          toolCallId: p.tool_call_id,
          // ~keep 行标题已展示 tool_call_id，正文只保留单次摘要，避免「状态待恢复」前缀重复堆叠。
          text: p.inspect_summary
            .replace(/^状态待恢复：/, "")
            .replace(/^工具调用\s+\S+\s+状态待恢复：/, ""),
          isError: true,
        });
        break;
      case "decision_requested":
        if (!isReplaying) setThreadStatus(env.thread_id, "waiting_decision");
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
        const hadThreadDecision = pendingDecisions().some(
          (decision) => decision.thread_id === env.thread_id,
        );
        pendingDecisions.update((list) =>
          list.filter((decision) => decision.decision_token !== p.decision_token),
        );
        syncNavFlags({ hasPendingDecision: pendingDecisions().length > 0 });
        const threadRemaining = pendingDecisions().some(
          (decision) => decision.thread_id === env.thread_id,
        );
        if (!isReplaying && hadThreadDecision && !threadRemaining) {
          setThreadStatus(env.thread_id, "running");
        }
        const actor = p.actor ? `(${p.actor})` : "";
        const recoverySummary =
          p.outcome.status === "recovery_resolved" &&
          p.outcome.resolution.action === "mark_completed" &&
          p.outcome.resolution.summary
            ? `：${p.outcome.resolution.summary}`
            : "";
        const outcomeText =
          p.outcome.status === "recovery_resolved"
            ? `恢复裁决 ${p.outcome.resolution.action}（${
                p.outcome.resolution.action === "mark_completed"
                  ? `标记已完成${recoverySummary}`
                  : p.outcome.resolution.action === "mark_aborted"
                    ? "标记已中止"
                    : "验证后重规划"
              }）`
            : p.outcome.status;
        pushItem({
          role: "system",
          systemKind: "decision",
          text: `决策 ${p.decision_token} 已收口：${outcomeText}${actor}`,
        });
        if (!isReplaying && !threadRemaining) {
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
        const meterDelta = Math.max(0, curTokens - turnStartTokens);
        const deltaTokens = Math.max(turnUsageTokens, meterDelta);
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
        turnUsageTokens = 0;
        clearPendingSelfInputs(env.thread_id);
        clearCancellingFlag(env.thread_id);
        if (!isReplaying) {
          setThreadStatus(env.thread_id, "idle");
          void maybeDequeueFollowUp(env.thread_id);
        }
        break;
      }
      case "turn_cancelled": {
        streamingText.set("");
        reasoningText.set("");
        reasoningStartedAtMs = null;
        turnStartedAtMs = null;
        turnUsageTokens = 0;
        taskHeartbeat.set(null);
        clearPendingSelfInputs(env.thread_id);
        clearCancellingFlag(env.thread_id);
        if (!isReplaying) {
          followUpPaused.update((paused) => ({ ...paused, [env.thread_id]: true }));
          setThreadStatus(env.thread_id, "idle");
        }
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
        turnUsageTokens = 0;
        taskHeartbeat.set(null);
        clearPendingSelfInputs(env.thread_id);
        clearCancellingFlag(env.thread_id);
        if (!isReplaying) setThreadStatus(env.thread_id, "budget_exhausted");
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
        resetBudgetExhaustedStatus(env.thread_id);
        activeEpoch.set({
          epoch_id: p.epoch_id,
          thread_id: env.thread_id,
          epoch_index: p.epoch_index,
          model_id: p.model_id,
          start_seq: p.start_seq,
          end_seq: null,
          status: "active",
          rollup: p.rollup,
          handoff_cas_hash: p.handoff_cas_ref?.blake3 ?? null,
        });
        if (p.open_reason === "compacted") {
          const metadata = compactionMetadataFromRollup(p.rollup);
          const detail = compactionEventSummary(metadata);
          transcript.update((rows) => {
            for (let index = rows.length - 1; index >= 0; index -= 1) {
              if (rows[index].role === "epoch" && rows[index].epochKind === "compacted") {
                const next = rows.slice();
                next[index] = {
                  ...rows[index],
                  rollup: p.rollup,
                  title: "上下文已压缩",
                  text: detail || rows[index].text,
                };
                return next;
              }
            }
            return rows;
          });
          compactionAuditSeq += 1;
          compactionAudit.set(null);
          compactionAuditRef.set(null);
          compactionAuditError.set(null);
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
        resetBudgetExhaustedStatus(env.thread_id);
        activeEpoch.update((epoch) => (epoch ? { ...epoch, end_seq: p.end_seq } : epoch));
        pushItem({
          role: "epoch",
          epochKind: "compacted",
          createdAtMs: env.created_at_ms,
          epochId: p.closed_epoch_id,
          title: "上下文已压缩",
          text: `约 ${p.tokens_before} → 约 ${p.tokens_after} tokens（估算）`,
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
          const stepIndex = p.data?.step_index;
          const epochId =
            typeof p.data?.epoch_id === "string" ? p.data.epoch_id : "";
          if (stepIndex !== undefined) {
            const effort =
              typeof p.data?.reasoning_effort === "string"
                ? p.data.reasoning_effort
                : null;
            const durationMs =
              typeof p.data?.duration_ms === "number" ? p.data.duration_ms : undefined;
            debugTraceByStep[`${env.thread_id}:${epochId}:${stepIndex}`] = {
              effort,
              durationMs,
            };
          }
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
    // ~keep 回放到线程头部后统一落最终权威状态，再按最终状态决定是否恢复 Follow-up 出队。
    if (isReplayComplete(replayTargetThreadSeq, env.thread_seq)) {
      const finalStatus = replayAuthoritativeStatus;
      replayTargetThreadSeq = 0;
      replayAuthoritativeStatus = null;
      if (finalStatus) {
        setThreadStatus(env.thread_id, finalStatus);
        if (finalStatus === "idle") {
          void maybeDequeueFollowUp(env.thread_id);
        }
      }
    }
  };

  const applyDelta = (delta: EphemeralDelta) => {
    const deltaThread = (delta as { thread_id?: string }).thread_id;
    if (!thread().thread_id || deltaThread !== thread().thread_id) return;
    // ~keep 取消水位期间丢弃在途增量，防止已取消轮次继续灌入输出或把条目状态写回 running。
    if (
      dropIncomingDeltasThreads.has(thread().thread_id) &&
      (delta.kind === "assistant_text_delta" ||
        delta.kind === "reasoning_delta" ||
        delta.kind === "tool_output_chunk")
    ) {
      return;
    }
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
        if (item.status === "aborted" || item.status === "completed") {
          return item;
        }
        const prevChunks = item.outputChunks ?? [];
        if (
          typeof delta.offset_bytes === "number" &&
          prevChunks.some((chunk) => chunk.offsetBytes === delta.offset_bytes)
        ) {
          return item;
        }
        const nextOutput = boundToolOutputWindow(
          `${item.outputText ?? ""}${delta.chunk}`,
        );
        const nextChunks = appendBoundedOutputStreamChunk(
          prevChunks,
          delta.stream,
          delta.chunk,
          typeof delta.offset_bytes === "number" ? delta.offset_bytes : undefined,
        );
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
    const previousThreadId = thread().thread_id;
    activeThreadHint = attached.thread.thread_id;
    // ~keep 记录回放目标与最终权威状态；从 0 回放历史期间由 applyFactInner 屏蔽 Follow-up 等副作用。
    if (resetConversation || lastGlobalSeq() === 0) {
      replayTargetThreadSeq = attached.thread.head_thread_seq;
      replayAuthoritativeStatus = attached.thread.status;
    } else {
      replayTargetThreadSeq = 0;
      replayAuthoritativeStatus = null;
    }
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
      if (resetConversation) {
        meter.set({
          total_input_tokens: attached.thread.total_input_tokens,
          total_output_tokens: attached.thread.total_output_tokens,
          total_cached_tokens: attached.thread.total_cached_tokens,
          total_cost_micros: attached.thread.total_cost_micros,
          active_context_tokens_est: 0,
          context_window_limit: null,
          elapsed_ms: 0,
        });
      } else {
        meter.update((m) => ({
          ...m,
          total_input_tokens: attached.thread.total_input_tokens,
          total_output_tokens: attached.thread.total_output_tokens,
          total_cached_tokens: attached.thread.total_cached_tokens,
          total_cost_micros: attached.thread.total_cost_micros,
        }));
      }
      if (resetConversation) {
        const api = richOverlayApi();
        if (api) {
          for (const surfaceId of Array.from(richOpen)) api.close(surfaceId);
        }
        richOpen.clear();
        if (previousThreadId && previousThreadId !== attached.thread.thread_id) {
          clearPendingSelfInputs(previousThreadId);
        }
        surfaces.set([]);
        transcript.set([]);
        rawFacts.set([]);
        streamingText.set("");
        reasoningText.set("");
        taskHeartbeat.set(null);
        started.set(false);
        presences.set([]);
        expandedItemIds.set({});
        compactionAuditSeq += 1;
        compactionAudit.set(null);
        compactionAuditRef.set(null);
        compactionAuditError.set(null);
        mermaidGeneration += 1;
        mermaidInFlight.clear();
        mermaidBlocks.set({});
        mermaidLatestReady.set({});
        composerDraft.set("");
        composerAttachments.set([]);
        composerPasteChips.set([]);
        composerGeneration.update((n) => n + 1);
        localAttachmentCache.clear();
        reasoningStartedAtMs = null;
        turnStartedAtMs = null;
        turnStartTokens = 0;
        turnUsageTokens = 0;
        lastFailedLlmError = null;
        for (const key of Object.keys(debugTraceByStep)) delete debugTraceByStep[key];
        for (const key of Object.keys(casToolReadSeqByTool)) delete casToolReadSeqByTool[key];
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
    onConnectionState: handleConnectionState,
    onPresenceSnapshot: (entries) => {
      presences.set(
        entries.map((entry) => ({
          ...entry,
          thread_id: entry.thread_id ?? threadId,
        })),
      );
    },
  });

  const replaceSubscription = async (threadId: string, seq: number): Promise<void> => {
    unsubscribe?.();
    unsubscribe = null;
    try {
      const nextUnsub = await transport.subscribe(
        lastGlobalSeq(),
        threadId,
        streamHandlers(threadId),
      );
      if (disposed || seq !== attachSeq) {
        nextUnsub();
        return;
      }
      unsubscribe = nextUnsub;
      handleConnectionState("connected");
    } catch (err) {
      if (disposed || seq !== attachSeq) return;
      handleConnectionState("reconnecting");
      notifyConnectionError(errorMessage(err));
      scheduleConnectionRetry();
    }
  };

  const syncContextWindowLimit = () => {
    const catalog = models();
    const activeId = activeEpoch()?.model_id ?? catalog?.default_model_id;
    const limit =
      catalog?.models.find((model) => model.model_id === activeId)?.context_window ??
      null;
    if (limit && limit > 0 && meter().context_window_limit !== limit) {
      meter.update((current) => ({ ...current, context_window_limit: limit }));
    }
  };

  const refreshModels = async (): Promise<ListModelsResponse | null> => {
    try {
      const response = await transport.listModels(thread().thread_id || undefined);
      const activeModelId = activeEpoch()?.model_id;
      const effective =
        activeModelId && response.models.some((model) => model.model_id === activeModelId)
          ? { ...response, default_model_id: activeModelId }
          : response;
      batch(() => {
        models.set(effective);
        activeReasoningEffort.set(response.active_reasoning_effort ?? null);
      });
      syncContextWindowLimit();
      return effective;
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
    const seq = ++attachSeq;
    try {
      if (disposed) return;
      await restorePersistedDockLayout();
      if (isStaleAttach(disposed, seq, attachSeq)) return;
      let sessionPrincipal = await transport.getPrincipal();
      if (disposed || seq !== attachSeq) return;
      // ~keep 无头离线预览可用 Storage 注入只读主体；真实连接模式永远以服务端鉴权结果为准。
      if (transport.mode === "mock") {
        const preview = await readPreviewPrincipal();
        if (preview) sessionPrincipal = preview;
      }
      if (disposed || seq !== attachSeq) return;
      principal.set(sessionPrincipal);
      syncNavFlags({ isReadOnly: sessionPrincipal.role === "viewer" });
      if (transport.mode === "mock") {
        const previewSurfaces = await readPreviewSurfaces();
        if (previewSurfaces) surfaces.set(previewSurfaces);
      }
      if (disposed || seq !== attachSeq) return;
      const attached = await transport.attachThread(
        transport.projectRoot,
        undefined,
        activeThreadHint ?? undefined,
      );
      if (disposed || seq !== attachSeq) return;
      const previousThreadId = thread().thread_id;
      const switched =
        previousThreadId !== "" && previousThreadId !== attached.thread.thread_id;
      applyAttached(attached, switched);

      try {
        const mcp = await transport.getMcpStatus();
        if (disposed || seq !== attachSeq) return;
        mcpStatuses.set(mcp);
      } catch {
        if (disposed || seq !== attachSeq) return;
        mcpStatuses.set([]);
      }
      await refreshModels();
      if (disposed || seq !== attachSeq) return;
      await refreshThreads();
      if (disposed || seq !== attachSeq) return;

      await replaceSubscription(attached.thread.thread_id, seq);
    } catch (err) {
      if (disposed || seq !== attachSeq) return;
      handleConnectionState("reconnecting");
      notifyConnectionError(errorMessage(err));
      scheduleConnectionRetry();
    }
  };

  const submit = async (text: string, attachments?: CasRef[]): Promise<boolean> => {
    const trimmed = text.trim();
    if (trimmed === "") return false;
    if (isReadOnly()) return false;
    const tid = thread().thread_id;
    if (!tid) {
      pushItem({
        role: "system",
        text: "提交失败：当前尚未附着到任何线程",
        isError: true,
      });
      return false;
    }
    const currentStatus =
      threadStatusById[tid] ?? (thread().thread_id === tid ? thread().status : "idle");
    if (isBlockedThreadStatus(currentStatus)) {
      pushItem({
        role: "system",
        text: blockedThreadMessage(currentStatus),
        isError: true,
      });
      return false;
    }
    // ~keep 同帧退场：首条输入提交即隐藏空态，失败时按 startedBefore 回滚，空态本身永不落入历史流。
    const startedBefore = started();
    started.set(true);
    const key = `ui:${Date.now()}:${localCounter++}`;
    const pendingInput = beginSelfSubmission(tid, key);
    setThreadStatus(tid, "running");
    const finalAttachments = attachments ? [...attachments] : [];
    if (transport.mode !== "web-ws") {
      // ~keep TUI 无文件粘贴事件：显式 @ 本地媒体路径在提交前补传 CAS，避免模型只收到文本引用。
      const mentioned = Array.from(
        new Set(
          trimmed
            .split(/\s+/)
            .filter((token) => token.startsWith("@") && token.length > 1)
            .map((token) =>
              token.slice(1).replace(/[，。；：、,.!?;:）)\]】]+$/g, ""),
            )
            .filter((path) => localMediaContentType(path) !== null),
        ),
      );
      for (const path of mentioned) {
        const ref = await uploadLocalMedia(path);
        if (!ref) {
          cancelSelfSubmission(tid, pendingInput);
          setThreadStatus(tid, pendingInput.previousStatus);
          if (!startedBefore) started.set(false);
          pushItem({
            role: "system",
            text: `附件上传失败，已取消提交：@${path}`,
            isError: true,
          });
          return false;
        }
        if (!finalAttachments.some((item) => item.blake3 === ref.blake3)) {
          finalAttachments.push(ref);
        }
      }
    }
    try {
      await transport.submitInput(
        tid,
        trimmed,
        key,
        finalAttachments.length > 0 ? finalAttachments : undefined,
      );
      return true;
    } catch (err) {
      cancelSelfSubmission(tid, pendingInput);
      setThreadStatus(tid, pendingInput.previousStatus);
      if (!startedBefore) started.set(false);
      pushItem({
        role: "system",
        text: `提交失败：${errorMessage(err)}`,
        isError: true,
      });
      return false;
    }
  };

  const cancel = () => {
    if (isReadOnly()) return;
    const tid = thread().thread_id;
    if (!tid) return;
    const statusBefore =
      threadStatusById[tid] ?? (thread().thread_id === tid ? thread().status : "idle");
    const pausedBefore = Boolean(followUpPaused()[tid]);
    const activeTurn = statusBefore === "running" || nav().context.isRunning;
    if (activeTurn) {
      cancellingThreads.add(tid);
      dropIncomingDeltasThreads.add(tid);
      streamingText.set("");
      reasoningText.set("");
      reasoningStartedAtMs = null;
    }
    followUpPaused.update((paused) => ({ ...paused, [tid]: true }));
    const seq = (cancelRequestSeqByThread[tid] ?? 0) + 1;
    cancelRequestSeqByThread[tid] = seq;
    syncNavFlags({ isRunning: activeTurn, cancelling: activeTurn });
    void transport.cancelTurn(tid).catch((err) => {
      if (cancelRequestSeqByThread[tid] !== seq) return;
      cancellingThreads.delete(tid);
      dropIncomingDeltasThreads.delete(tid);
      followUpPaused.update((paused) => ({ ...paused, [tid]: pausedBefore }));
      syncNavFlags({
        isRunning: statusBefore === "running",
        cancelling: false,
      });
      pushItem({
        role: "system",
        text: `取消失败：${errorMessage(err)}`,
        isError: true,
      });
    });
  };

  const resolveDecision = (token: string, approve: boolean) => {
    if (isReadOnly()) return;
    const outcome: DecisionOutcome = approve ? { status: "approved" } : { status: "denied" };
    const actor = transport.mode === "web-ws" ? "web" : "tui";
    const key = `resolve:${token}:${actor}:${outcome.status}`;
    void transport.resolveDecision(token, outcome, actor, key).catch((err) => {
      pushItem({
        role: "system",
        text: `决策提交失败：${errorMessage(err)}`,
        isError: true,
      });
    });
  };

  const resolveRecoveryDecision = (
    token: string,
    resolution: RecoveryResolution,
  ) => {
    if (isReadOnly()) return;
    const actor = transport.mode === "web-ws" ? "web" : "tui";
    const key = `resolve:${token}:${actor}:recovery:${resolution.action}:${
      resolution.action === "mark_completed" ? resolution.summary : ""
    }`;
    const outcome: DecisionOutcome = {
      status: "recovery_resolved",
      resolution,
    };
    void transport.resolveDecision(token, outcome, actor, key).catch((err) => {
      pushItem({
        role: "system",
        text: `决策提交失败：${errorMessage(err)}`,
        isError: true,
      });
    });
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
        if (!updated) return;
        revision = updated.revision ?? revision + 1;
      } else {
        const current = surfaces().find((item) => item.surface_id === surface.surface_id);
        if (current) revision = current.revision ?? revision;
      }
      const prompt = (action.prompt ?? action.label ?? "").trim();
      const content = `[surface:${surface.surface_id}@rev${revision}] ${prompt}`.trimEnd();
      const tid = thread().thread_id;
      if (!tid) {
        pushItem({
          role: "system",
          text: "Surface 动作提交失败：当前尚未附着线程",
          isError: true,
        });
        return;
      }
      const currentStatus =
        threadStatusById[tid] ?? (thread().thread_id === tid ? thread().status : "idle");
      if (
        currentStatus === "waiting_decision" ||
        currentStatus === "needs_recovery" ||
        currentStatus === "archived"
      ) {
        pushItem({
          role: "system",
          text: "当前线程状态不允许提交 Surface 动作",
          isError: true,
        });
        return;
      }
      started.set(true);
      const key = `surface:${surface.surface_id}:${action.id}:${Date.now()}:${localCounter++}`;
      const pendingInput = beginSelfSubmission(tid, key);
      setThreadStatus(tid, "running");
      try {
        await transport.submitInput(tid, content, key);
      } catch (err) {
        cancelSelfSubmission(tid, pendingInput);
        setThreadStatus(tid, pendingInput.previousStatus);
        throw err;
      }
    };
    void run().catch((err) => {
      pushItem({
        role: "system",
        text: `Surface 动作提交失败：${errorMessage(err)}`,
        isError: true,
      });
    });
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
        models.update((catalog) =>
          catalog
            ? { ...catalog, default_model_id: response.target_model_id }
            : catalog,
        );
        if (
          response.thread_id === thread().thread_id &&
          (response.effective_at === "immediate" || response.applied_immediately)
        ) {
          activeEpoch.update((epoch) =>
            epoch
              ? { ...epoch, model_id: response.target_model_id }
              : epoch,
          );
        }
        syncContextWindowLimit();
        if (mode === "fork" || response.resolved_mode === "fork") {
          const forkedId = response.forked_thread_id ?? response.thread_id;
          if (forkedId && forkedId !== thread().thread_id) {
            await switchThread(forkedId);
          }
        }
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
      pushToast(`上下文压缩失败：${errorMessage(err)}`, "error");
      pushItem({
        role: "system",
        text: `上下文压缩失败：${errorMessage(err)}。当前上下文保持不变，可重新运行 /compact 重试。`,
        isError: true,
      });
      return null;
    }
  };

  const loadCompactionAudit = async (requestedRef?: string | null): Promise<void> => {
    const resolved =
      requestedRef ??
      compactionAuditRef() ??
      compactionMetadataFromRollup(activeEpoch()?.rollup)?.audit_cas_ref ??
      null;
    if (!resolved) {
      compactionAudit.set(null);
      compactionAuditRef.set(null);
      compactionAuditError.set("当前上下文没有可用的压缩审计记录");
      return;
    }
    if (resolved === compactionAuditRef() && compactionAudit() && !compactionAuditError()) return;
    const seq = compactionAuditSeq + 1;
    compactionAuditSeq = seq;
    compactionAuditRef.set(resolved);
    compactionAuditError.set(null);
    try {
      const maxBytes = 8 * 1024 * 1024;
      let offset = 0;
      let text = "";
      let truncated = true;
      let checkedSize = false;
      while (truncated) {
        const page = await transport.readCasBlob(resolved, offset, 65_536);
        if (compactionAuditSeq !== seq) return;
        if (!page) throw new Error("压缩审计记录读取失败");
        if (!checkedSize) {
          checkedSize = true;
          if (page.byte_len > maxBytes) {
            throw new Error("压缩审计记录超过 8 MiB，当前视图无法完整加载");
          }
        }
        text += page.content;
        offset = page.offset + utf8ByteLength(page.content);
        truncated = page.truncated;
        if (offset > maxBytes && truncated) {
          throw new Error("压缩审计记录超过 8 MiB，当前视图无法完整加载");
        }
      }
      if (compactionAuditSeq !== seq) return;
      const parsed = JSON.parse(text) as CompactionAudit;
      batch(() => {
        compactionAudit.set(parsed);
        compactionAuditError.set(null);
      });
    } catch (err) {
      if (compactionAuditSeq !== seq) return;
      batch(() => {
        compactionAudit.set(null);
        compactionAuditError.set(errorMessage(err));
      });
    }
  };

  const openCompactionInspect = async (auditRef?: string | null): Promise<void> => {
    setItemExpanded("inspect:compaction", true);
    dispatchNav({ type: "OPEN_INSPECT", tab: "traceAndDiff" });
    await loadCompactionAudit(auditRef);
  };

  const newThread = async (
    req?: Partial<CreateThreadRequest>,
  ): Promise<AttachThreadResponse | null> => {
    if (isReadOnly()) return null;
    const seq = ++attachSeq;
    try {
      const created = await transport.createThread({
        project_root: req?.project_root ?? transport.projectRoot,
        ...req,
      });
      if (disposed || seq !== attachSeq) return null;
      applyAttached(created, true);
      await replaceSubscription(created.thread.thread_id, seq);
      if (disposed || seq !== attachSeq) return null;
      await refreshModels();
      if (disposed || seq !== attachSeq) return null;
      await refreshThreads();
      if (disposed || seq !== attachSeq) return null;
      return created;
    } catch (err) {
      if (disposed || seq !== attachSeq) return null;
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
    const seq = ++attachSeq;
    try {
      const attached = await transport.attachThread(transport.projectRoot, undefined, trimmed);
      if (disposed || seq !== attachSeq) return null;
      applyAttached(attached, true);
      await replaceSubscription(attached.thread.thread_id, seq);
      if (disposed || seq !== attachSeq) return null;
      await refreshModels();
      if (disposed || seq !== attachSeq) return null;
      await refreshThreads();
      if (disposed || seq !== attachSeq) return null;
      return attached;
    } catch (err) {
      if (disposed || seq !== attachSeq) return null;
      pushItem({
        role: "system",
        text: `切换线程失败：${errorMessage(err)}`,
        isError: true,
      });
      return null;
    }
  };

  const followUpsFor = (threadId?: string): FollowUpItem[] => {
    const tid = threadId ?? thread().thread_id;
    if (!tid) return [];
    return followUpQueues()[tid] ?? [];
  };

  const enqueueFollowUp = (
    threadIdOrContent: string,
    maybeContent?: string,
    attachments?: CasRef[],
  ): FollowUpItem | null => {
    if (isReadOnly()) return null;
    let threadId = threadIdOrContent;
    let content = maybeContent;
    if (content === undefined) {
      threadId = thread().thread_id;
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
    followUpQueues.update((queues) => appendFollowUp(queues, threadId, item));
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
    let changed = false;
    followUpQueues.update((queues) => {
      const result = editFollowUpInQueues(queues, itemId, content, threadId);
      changed = result.changed;
      return result.queues;
    });
    return changed;
  };

  const removeFollowUp = (threadIdOrItemId: string, maybeItemId?: string): boolean => {
    const threadId = maybeItemId === undefined ? null : threadIdOrItemId;
    const itemId = maybeItemId === undefined ? threadIdOrItemId : maybeItemId;
    let changed = false;
    followUpQueues.update((queues) => {
      const result = removeFollowUpFromQueues(queues, itemId, threadId);
      changed = result.changed;
      return result.queues;
    });
    return changed;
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
    if (autoDequeueInFlight.has(threadId) || submittingFollowUpIds.has(item.id)) return false;
    const currentStatus =
      threadStatusById[threadId] ?? (thread().thread_id === threadId ? thread().status : "idle");
    if (
      currentStatus === "waiting_decision" ||
      currentStatus === "needs_recovery" ||
      currentStatus === "archived"
    ) {
      pushItem({
        role: "system",
        text: "当前线程处于阻断或归档状态，暂不能插队提交",
        isError: true,
      });
      return false;
    }
    autoDequeueInFlight.add(threadId);
    submittingFollowUpIds.add(item.id);
    const pendingInput = beginSelfSubmission(threadId, item.idempotency_key);
    setThreadStatus(threadId, "running");
    try {
      await transport.submitInput(threadId, item.content, item.idempotency_key, item.attachments);
      started.set(true);
      removeFollowUp(item.id);
      return true;
    } catch (err) {
      cancelSelfSubmission(threadId, pendingInput);
      setThreadStatus(threadId, pendingInput.previousStatus);
      pushItem({
        role: "system",
        text: `Follow-up 插队失败：${errorMessage(err)}`,
        isError: true,
      });
      return false;
    } finally {
      submittingFollowUpIds.delete(item.id);
      autoDequeueInFlight.delete(threadId);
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
    const threadId = thread().thread_id;
    if (!threadId) return null;
    const seq = (casToolReadSeqByTool[toolCallId] ?? 0) + 1;
    casToolReadSeqByTool[toolCallId] = seq;
    const item = transcript().find((row) => row.toolCallId === toolCallId);
    const blake3 = item?.casRef?.blake3;
    if (!blake3) return null;
    const cap = maxBytes ?? 16_384;
    try {
      const response = await transport.readCasBlob(blake3, undefined, cap, cap);
      if (
        casToolReadSeqByTool[toolCallId] !== seq ||
        thread().thread_id !== threadId ||
        !transcript().some((row) => row.toolCallId === toolCallId)
      ) {
        return null;
      }
      transcript.update((rows) =>
        rows.map((row) => {
          if (row.toolCallId !== toolCallId) return row;
          const prefix = response.offset > 0 ? `…(已跳过前 ${response.offset} 字节)…\n` : "";
          const nextOutput = `${prefix}${response.content}`;
          return {
            ...row,
            outputText: nextOutput,
            text: nextOutput,
            outputChunks: [],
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
    const threadId = thread().thread_id;
    if (!threadId) return null;
    const seq = (casToolReadSeqByTool[toolCallId] ?? 0) + 1;
    casToolReadSeqByTool[toolCallId] = seq;
    const item = transcript().find((row) => row.toolCallId === toolCallId);
    const blake3 = item?.casRef?.blake3;
    if (!blake3) return null;
    const offset = typeof item?.offset === "number" ? item.offset : 0;
    try {
      const response = await transport.readCasBlob(blake3, offset, maxBytes);
      if (
        casToolReadSeqByTool[toolCallId] !== seq ||
        thread().thread_id !== threadId ||
        !transcript().some((row) => row.toolCallId === toolCallId)
      ) {
        return null;
      }
      transcript.update((rows) =>
        rows.map((row) => {
          if (row.toolCallId !== toolCallId) return row;
          const nextOutput = `${row.outputText ?? ""}${response.content}`;
          return {
            ...row,
            outputText: nextOutput,
            text: nextOutput,
            outputChunks: [],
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

  const renderMermaid = (
    source: string,
    width: number,
    channel: MermaidChannel = "ascii",
  ): Promise<MermaidRenderState | null> => {
    const sourceHash = mermaidSourceHash(source);
    const key = mermaidRenderKey(source, width, channel);
    const baseKey = mermaidBaseKey(source, channel);
    const cached = mermaidBlocks()[key];
    if (
      cached &&
      (cached.status === "ready" || cached.status === "fallback") &&
      cached.sourceHash === sourceHash &&
      cached.channel === channel
    ) {
      return Promise.resolve(cached);
    }
    const pending = mermaidInFlight.get(key);
    if (pending) return pending;

    const requestGeneration = mermaidGeneration;
    mermaidBlocks.update((blocks) => ({
      ...blocks,
      [key]: {
        source,
        sourceHash,
        width,
        channel,
        status: "loading",
        lines: null,
        svg: null,
      },
    }));
    const request = (async (): Promise<MermaidRenderState | null> => {
      let rendered: { lines?: string[] | null; svg?: string | null } | null = null;
      try {
        rendered = await transport.renderMermaid(source, width);
      } catch {
        rendered = null;
      }
      if (requestGeneration !== mermaidGeneration) return null;
      const lines =
        channel === "ascii" && Array.isArray(rendered?.lines) && rendered.lines.length > 0
          ? rendered.lines
          : null;
      const svg =
        channel === "svg" &&
        typeof rendered?.svg === "string" &&
        rendered.svg.length > 0
          ? rendered.svg
          : null;
      const next: MermaidRenderState = {
        source,
        sourceHash,
        width,
        channel,
        status: lines || svg ? "ready" : "fallback",
        lines,
        svg,
      };
      const protectedKeys = [
        ...Object.values(mermaidLatestReady()),
        ...Array.from(mermaidInFlight.keys()),
        key,
      ];
      mermaidBlocks.update((blocks) =>
        pruneMermaidBlocks(
          { ...blocks, [key]: next },
          protectedKeys,
          MERMAID_CACHE_LIMIT,
        ),
      );
      if (next.status === "ready") {
        mermaidLatestReady.update((latest) => ({ ...latest, [baseKey]: key }));
      }
      return next;
    })();
    mermaidInFlight.set(key, request);
    void request.then(
      () => {
        if (mermaidInFlight.get(key) === request) mermaidInFlight.delete(key);
      },
      () => {
        if (mermaidInFlight.get(key) === request) mermaidInFlight.delete(key);
      },
    );
    return request;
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
      setColorScheme(mode);
    }
  };

  const toggleLatestToolFold = (): boolean => {
    const rows = transcript();
    const nonFoldable = new Set(["read", "glob", "grep", "surface"]);
    for (let index = rows.length - 1; index >= 0; index -= 1) {
      const item = rows[index];
      if (
        item.role === "tool" &&
        item.toolCallId &&
        !nonFoldable.has(item.wireName ?? "")
      ) {
        return toggleToolExpanded(item.toolCallId);
      }
      if (item.role === "assistant" && (item.reasoningText ?? "").length > 0) {
        toggleItemExpanded(`reasoning:${item.id}`);
        return true;
      }
    }
    return false;
  };

  const setInspectTab = (tab: InspectTab) => {
    if (tab === "traceAndDiff" || tab === "payloadViewer" || tab === "compare") {
      dispatchNav({ type: "SWITCH_INSPECT_TAB", tab });
    }
  };

  // ~keep 宽度不是独立信号：由导航状态机 Slot.widthRatio + 视口列数纯函数派生。
  const dockWidths = (): ResolvedDockWidths => {
    const context = nav().context;
    return resolveDockWidths(context.docks, context.viewportCols);
  };

  const closeDockViewMenu = () => {
    if (dockViewMenu()) dispatchNav({ type: "CLOSE_DOCK_VIEW_MENU" });
  };

  const closeDockViewMenuFor = (edge: DockEdge) => {
    const current = dockViewMenu();
    if (current && current.edge === edge) {
      dispatchNav({ type: "CLOSE_DOCK_VIEW_MENU" });
    }
  };

  const dispatchDockCommand = (command: DockLayoutCommand) => {
    switch (command.type) {
      case "MOVE_VIEW":
        activeDock.set(command.to);
        break;
      case "TOGGLE_SLOT":
      case "OPEN_SLOT":
      case "CLOSE_SLOT":
      case "SET_WIDTH_RATIO":
      case "SET_SPLIT_RATIO":
      case "SET_PANE_RATIOS":
      case "SET_ACTIVE_VIEW":
      case "OPEN_VIEW":
      case "SPLIT_PANE":
      case "MERGE_PANE":
      case "CLOSE_PANE":
        activeDock.set(command.edge);
        break;
      default:
        break;
    }
    dispatchNav({ type: "DOCK_LAYOUT", command });
  };

  const toggleDock = (side: DockEdge) => {
    closeDockViewMenuFor(side);
    activeDock.set(side);
    dispatchNav({ type: "TOGGLE_DOCK", edge: side });
  };

  const closeDock = (side: DockEdge) => {
    closeDockViewMenuFor(side);
    dispatchNav({ type: "CLOSE_DOCK", edge: side });
  };

  const openDockView = (widgetId: string, edge: DockEdge) => {
    if (!isDockViewId(widgetId)) return;
    const wasOpen = nav().context.docks[edge].open;
    dispatchDockCommand({ type: "OPEN_VIEW", edge, view: widgetId });
    // ~keep 空间不足时不显示实体侧栏：沿用旧回落入口（左栏覆盖层 / 右栏 S3 Inspect），openIntent 已由 OPEN_VIEW 保留。
    if (!wasOpen && !canShowDocks(nav().context)) {
      dispatchNav({ type: "TOGGLE_DOCK", edge });
    }
  };

  const switchDockView = (
    edge: DockEdge,
    widget: string,
    pane: DockPaneKey | number = "primary",
  ) => {
    if (!isDockViewId(widget)) return;
    dispatchDockCommand({
      type: "SET_ACTIVE_VIEW",
      edge,
      view: widget,
      paneIndex: paneIndexForKey(pane),
    });
  };

  const moveDockView = (fromEdge: DockEdge, view?: string) => {
    const group = nav().context.docks[fromEdge].group;
    const id = view ?? group.panes[0]?.id ?? null;
    if (!id || !isDockViewId(id)) return;
    dispatchDockCommand({
      type: "MOVE_VIEW",
      view: id,
      from: fromEdge,
      to: otherDockEdge(fromEdge),
      placement: "tabStrip",
    });
  };

  const splitDockPane = (edge: DockEdge, view?: string) => {
    const group = nav().context.docks[edge].group;
    // ~keep 每次分屏追加一个竖向分屏，最多 MAX_DOCK_PANES 个；无候选或已达上限时静默 no-op。
    if (!view && nextSplitCandidate(group) === null) return;
    const target = view && isDockViewId(view) ? view : nextSplitCandidate(group);
    if (!target) return;
    dispatchDockCommand({ type: "SPLIT_PANE", edge, view: target });
  };

  const mergeDockPane = (edge: DockEdge) => {
    dispatchDockCommand({ type: "MERGE_PANE", edge });
  };

  const setSplitRatio = (edge: DockEdge, ratio: number) => {
    dispatchDockCommand({ type: "SET_SPLIT_RATIO", edge, ratio });
  };

  const setDockWidth = (side: DockEdge, cols: number) => {
    const ratio = dockWidthRatioForCols(cols, nav().context.viewportCols);
    dispatchDockCommand({ type: "SET_WIDTH_RATIO", edge: side, ratio });
  };

  const openDockViewMenu = (
    edge: DockEdge,
    pane: DockPaneKey | number = "primary",
  ) => {
    const context = nav().context;
    const slot = context.docks[edge];
    if (!slot.open || !canShowDocks(context)) return;
    const group = slot.group;
    const paneIndex = paneIndexForKey(pane);
    const view = group.panes[paneIndex] ?? null;
    if (!view) return;
    activeDock.set(edge);
    dispatchNav({ type: "OPEN_DOCK_VIEW_MENU", edge, paneIndex });
  };

  const dispose = () => {
    disposed = true;
    mermaidGeneration += 1;
    mermaidInFlight.clear();
    clearConnectionRetry();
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
    submittingFollowUpIds.clear();
    for (const timer of toastTimers.values()) clearTimeout(timer);
    toastTimers.clear();
    transport.close?.();
  };

  void restorePersistedDockLayout();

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
    compactionAudit,
    compactionAuditRef,
    compactionAuditError,
    lastGlobalSeq,
    models,
    activeReasoningEffort,
    followUpQueues,
    followUpPaused,
    nav,
    inspectTab,
    docks,
    viewportCols,
    toasts,
    frameTickets,
    themeMode,
    expandedItemIds,
    connectionState,
    lightbox,
    mermaidBlocks,
    mermaidLatestReady,
    composerDraft,
    composerAttachments,
    composerPasteChips,
    composerHistory,
    composerFocusRequest,
    transcriptFocusRequest,
    focusZone,
    composerGeneration,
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
    resolveRecoveryDecision,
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
    loadCompactionAudit,
    openCompactionInspect,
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
    closeDock,
    openDockView,
    switchDockView,
    moveDockView,
    splitDockPane,
    mergeDockPane,
    setSplitRatio,
    dockWidths,
    setDockWidth,
    dispatchDockCommand,
    openDockViewMenu,
    closeDockViewMenu,
    dockViewMenu,
    activeDock,
    pushToast,
    dismissToast,
    setThemeMode,
    setComposerDraft,
    clearComposerDraft,
    pushComposerHistory,
    addComposerAttachment,
    addComposerAttachmentFor,
    removeComposerAttachment,
    addComposerPasteChip,
    toggleComposerPasteChip,
    removeComposerPasteChip,
    putCasBlob,
    attachLocalFile,
    listProjectFiles,
    listSkills,
    previewModelSwitch,
    requestComposerFocus,
    requestTranscriptFocus,
    setFocusZone,
    setKeybinding,
    toggleLatestToolFold,
  };
}
