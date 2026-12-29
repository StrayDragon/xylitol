//! 事件驱动微内核核心状态机：`CoreEngine`、单写者提交、极简 ReAct 主循环、协作取消、崩溃恢复与决策唤醒。

use crate::catchup::{EventBus, subscribe_with_catchup};
use crate::defaults::{
    AutoAllowGate, DefaultHookRunner, DirectLocalExecutor, MinimalContextProjector,
    materialize_exec_output,
};
use crate::upcaster::UpcasterRegistry;
use std::any::Any;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_sdk::*;

/// 可注入时钟端口：生产使用系统时间，测试可确定性快进（严禁 `thread::sleep`）。
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// 系统墙钟实现。
#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// 可手动推进的确定性时钟（用于 24 小时挂起唤醒、超时过期等测试）。
#[derive(Debug)]
pub struct ManualClock {
    now_ms: AtomicI64,
}

impl ManualClock {
    pub fn new(initial_ms: i64) -> Self {
        Self {
            now_ms: AtomicI64::new(initial_ms),
        }
    }

    pub fn advance_ms(&self, delta_ms: i64) -> i64 {
        self.now_ms.fetch_add(delta_ms, Ordering::SeqCst) + delta_ms
    }

    pub fn set_ms(&self, value_ms: i64) {
        self.now_ms.store(value_ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// 仅在运行时内存可见的轮次围栏标识，严禁序列化进入 `[[Fact]]` 或线协议（`@req:r10`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TurnRuntimeId(u64);

struct QueuedSteer {
    content: PayloadOrCas,
    attachments: Vec<CasRef>,
    source: String,
    idempotency_key: Option<IdempotencyKey>,
}

type SteerQueue = Arc<Mutex<VecDeque<QueuedSteer>>>;

type ThreadToolMap = BTreeMap<String, Arc<dyn Tool>>;

struct ActiveTurnHandle {
    runtime_id: TurnRuntimeId,
    correlation_id: CorrelationId,
    cancel: CancellationToken,
    steer_queue: SteerQueue,
    done_notify: Arc<Notify>,
}

/// 轮次生命周期外部租约（如 Host 层的同仓写锁许可），在轮次终止或挂起释放协程时自动 drop。
pub type TurnLease = Box<dyn Any + Send + Sync>;

struct ActiveTurnGuard {
    engine: Arc<CoreEngine>,
    thread_id: ThreadId,
    runtime_id: TurnRuntimeId,
    _turn_lease: Option<TurnLease>,
}

impl Drop for ActiveTurnGuard {
    fn drop(&mut self) {
        let mut guard = self
            .engine
            .active_turns
            .lock()
            .expect("active_turns mutex poisoned");
        if let Some(handle) = guard.get(&self.thread_id)
            && handle.runtime_id == self.runtime_id
        {
            let removed = guard.remove(&self.thread_id);
            if let Some(h) = removed {
                h.done_notify.notify_waiters();
            }
        }
    }
}

/// `CoreEngine` 构造依赖包（纯端口装配，零 `rutis` / SQLite / HTTP 依赖）。
pub struct CoreDependencies {
    pub store: Arc<dyn FactStore>,
    pub cas: Arc<dyn CasStore>,
    pub snapshots: Arc<dyn SnapshotDriver>,
    pub exec_driver: Option<Arc<dyn ExecDriver>>,
    pub decision_gate: Option<Arc<dyn DecisionGate>>,
    pub provider: Arc<dyn ModelProvider>,
    pub projector: Option<Arc<dyn ContextProjector>>,
    pub hooks: Option<Arc<dyn HookRunner>>,
    pub upcasters: Option<Arc<UpcasterRegistry>>,
    pub clock: Option<Arc<dyn Clock>>,
    pub default_config: HarnessConfigSnapshot,
    pub fact_bus_capacity: usize,
    pub delta_bus_capacity: usize,
    pub retry_base_backoff: Duration,
}

/// 创建 `[[Thread]]` 请求。
#[derive(Debug, Clone)]
pub struct CreateThreadRequest {
    pub thread_id: Option<ThreadId>,
    pub session_id: Option<SessionId>,
    pub project_root: PathBuf,
    pub worktree_path: Option<PathBuf>,
    pub parent_thread_id: Option<ThreadId>,
    pub fork_at_seq: Option<u64>,
    pub title: Option<String>,
    pub initial_goal: Option<String>,
}

/// 提交用户输入请求。
#[derive(Debug, Clone)]
pub struct SubmitInputRequest {
    pub thread_id: ThreadId,
    pub content: String,
    pub attachments: Vec<CasRef>,
    pub source: String,
    pub idempotency_key: Option<IdempotencyKey>,
}

/// 提交输入结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitInputOutcome {
    /// 启动了新的执行轮次。
    TurnStarted { correlation_id: CorrelationId },
    /// 当前 `[[Thread]]` 正在运行中，已排入有序 steer 队列等待下一步边界落盘。
    QueuedSteer { correlation_id: CorrelationId },
}

/// 决策裁决提交结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveDecisionOutcome {
    AlreadyResolved,
    Resumed { correlation_id: CorrelationId },
    Rejected { status: String },
    RecoveryApplied,
}

/// 启动期崩溃恢复汇总。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BootReconcileReport {
    pub expired_decisions_closed: usize,
    pub auto_recovered_completed: usize,
    pub auto_recovered_aborted: usize,
    pub marked_indeterminate: usize,
}

struct PlannedCallState {
    tool_call_id: ToolCallId,
    wire_name: String,
    side_effect: SideEffectClass,
    arguments_json: serde_json::Value,
    already_approved: bool,
    attempt_no: u32,
}

struct ResumeContext {
    step_index: u32,
    planned_calls: Vec<PlannedCallState>,
}

/// 可选 OT2 窗口压缩决策（由外部策略模块生成，内核本身不写死压缩策略）。
#[derive(Debug, Clone)]
pub struct CompactionDecision {
    pub strategy: CompactionStrategy,
    pub handoff_text: String,
    pub next_rollup: EpochRollup,
    pub tokens_before: u64,
    pub tokens_after: u64,
}

/// 可选 OT2 窗口压力守卫端口（10 分钟可删，未挂载时零开销直通）。
#[async_trait::async_trait]
pub trait ContextWindowGuard: Send + Sync {
    /// 在发起模型调用前检查当前投影请求是否需要触发纪元压缩与回水。
    async fn maybe_compact(
        &self,
        thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        req: &LlmRequest,
        cancel: CancellationToken,
    ) -> Result<Option<CompactionDecision>, CoreError>;
}

/// 不走事实账本与审批链的临时工具执行结果；仅压缩模式只读工具门可调用。
#[derive(Debug, Clone)]
pub struct EphemeralToolResult {
    pub is_error: bool,
    pub content: String,
    pub exit_code: Option<i32>,
    /// 是否真正调用了工具；能力未获准或未注册时保持 false，不执行也不计入已执行工具。
    pub executed: bool,
}

/// 事件驱动微内核主引擎。
pub struct CoreEngine {
    store: Arc<dyn FactStore>,
    cas: Arc<dyn CasStore>,
    snapshots: Arc<dyn SnapshotDriver>,
    exec_driver: Arc<dyn ExecDriver>,
    decision_gate: Arc<dyn DecisionGate>,
    provider: Arc<dyn ModelProvider>,
    projector: Arc<dyn ContextProjector>,
    hooks: Arc<dyn HookRunner>,
    upcasters: Arc<UpcasterRegistry>,
    clock: Arc<dyn Clock>,
    bus: EventBus,
    tools: RwLock<BTreeMap<String, Arc<dyn Tool>>>,
    default_config: RwLock<HarnessConfigSnapshot>,
    thread_configs: RwLock<HashMap<ThreadId, HarnessConfigSnapshot>>,
    thread_tools: RwLock<HashMap<ThreadId, ThreadToolMap>>,
    window_guard: RwLock<Option<Arc<dyn ContextWindowGuard>>>,
    active_turns: Mutex<HashMap<ThreadId, ActiveTurnHandle>>,
    next_runtime_id: AtomicU64,
    retry_base_backoff: Duration,
}

impl CoreEngine {
    /// 装配微内核实例（未指定的缝面自动填充 V1 零开销默认实现）。
    pub fn new(deps: CoreDependencies) -> Arc<Self> {
        let exec_driver = deps
            .exec_driver
            .unwrap_or_else(|| Arc::new(DirectLocalExecutor::new(Arc::clone(&deps.cas))));
        let decision_gate = deps
            .decision_gate
            .unwrap_or_else(|| Arc::new(AutoAllowGate::default()));
        let projector = deps
            .projector
            .unwrap_or_else(|| Arc::new(MinimalContextProjector));
        let hooks = deps.hooks.unwrap_or_else(|| {
            Arc::new(DefaultHookRunner::new(
                Arc::clone(&exec_driver),
                Arc::clone(&deps.cas),
            ))
        });
        let upcasters = deps
            .upcasters
            .unwrap_or_else(|| Arc::new(UpcasterRegistry::new()));
        let clock = deps.clock.unwrap_or_else(|| Arc::new(SystemClock));
        let bus = EventBus::new(
            deps.fact_bus_capacity.max(64),
            deps.delta_bus_capacity.max(128),
        );

        Arc::new(Self {
            store: deps.store,
            cas: deps.cas,
            snapshots: deps.snapshots,
            exec_driver,
            decision_gate,
            provider: deps.provider,
            projector,
            hooks,
            upcasters,
            clock,
            bus,
            tools: RwLock::new(BTreeMap::new()),
            default_config: RwLock::new(deps.default_config),
            thread_configs: RwLock::new(HashMap::new()),
            thread_tools: RwLock::new(HashMap::new()),
            window_guard: RwLock::new(None),
            active_turns: Mutex::new(HashMap::new()),
            next_runtime_id: AtomicU64::new(1),
            retry_base_backoff: deps.retry_base_backoff,
        })
    }

    /// 注册一个工具端口实现。
    pub fn register_tool(&self, tool: Arc<dyn Tool>) {
        let name = tool.descriptor().wire_name.clone();
        self.tools
            .write()
            .expect("tools lock poisoned")
            .insert(name, tool);
    }

    /// 注销指定线协议名的工具实现（下一次新轮次开启时自动触发新 `[[ContextEpoch]]`）。
    pub fn unregister_tool(&self, wire_name: &str) {
        self.tools
            .write()
            .expect("tools lock poisoned")
            .remove(wire_name);
    }

    /// 原子替换全部已注册工具清单（用于跨模型/配置切换场景）。
    pub fn replace_tools(&self, tools: Vec<Arc<dyn Tool>>) {
        let mut next = BTreeMap::new();
        for tool in tools {
            next.insert(tool.descriptor().wire_name.clone(), tool);
        }
        *self.tools.write().expect("tools lock poisoned") = next;
    }

    /// 挂载可选 OT2 窗口压力守卫（未挂载则零开销直通）。
    pub fn set_window_guard(&self, guard: Arc<dyn ContextWindowGuard>) {
        *self
            .window_guard
            .write()
            .expect("window_guard lock poisoned") = Some(guard);
    }

    /// 更新默认配置快照（新开启的 `[[ContextEpoch]]` 将绑定新哈希）。
    pub fn set_default_config(&self, config: HarnessConfigSnapshot) {
        *self
            .default_config
            .write()
            .expect("default_config lock poisoned") = config;
    }

    /// 读取当前默认配置快照。
    pub fn default_config(&self) -> HarnessConfigSnapshot {
        self.default_config
            .read()
            .expect("default_config lock poisoned")
            .clone()
    }

    /// 为指定 `[[Thread]]` 绑定独立配置快照，未设时透明回退全局默认配置。
    pub fn set_thread_config(&self, thread_id: &ThreadId, config: HarnessConfigSnapshot) {
        self.thread_configs
            .write()
            .expect("thread_configs lock poisoned")
            .insert(thread_id.clone(), config);
    }

    /// 清除指定 `[[Thread]]` 的配置覆盖，恢复全局默认配置。
    pub fn clear_thread_config(&self, thread_id: &ThreadId) {
        self.thread_configs
            .write()
            .expect("thread_configs lock poisoned")
            .remove(thread_id);
    }

    /// 解析指定 `[[Thread]]` 当前生效的配置快照（per-thread 覆盖优先于全局默认）。
    pub fn effective_config(&self, thread_id: &ThreadId) -> HarnessConfigSnapshot {
        self.thread_configs
            .read()
            .expect("thread_configs lock poisoned")
            .get(thread_id)
            .cloned()
            .unwrap_or_else(|| self.default_config())
    }

    /// 为指定 `[[Thread]]` 绑定独立工具集，未设时透明回退全局工具表。
    pub fn set_thread_tools(&self, thread_id: &ThreadId, tools: Vec<Arc<dyn Tool>>) {
        let mut next = ThreadToolMap::new();
        for tool in tools {
            next.insert(tool.descriptor().wire_name.clone(), tool);
        }
        self.thread_tools
            .write()
            .expect("thread_tools lock poisoned")
            .insert(thread_id.clone(), next);
    }

    /// 清除指定 `[[Thread]]` 的工具覆盖，恢复全局工具表。
    pub fn clear_thread_tools(&self, thread_id: &ThreadId) {
        self.thread_tools
            .write()
            .expect("thread_tools lock poisoned")
            .remove(thread_id);
    }

    /// 解析指定 `[[Thread]]` 生效的单个工具；覆盖存在时不回退全局同名工具。
    pub fn resolve_tool_for(&self, thread_id: &ThreadId, wire_name: &str) -> Option<Arc<dyn Tool>> {
        {
            let thread_guard = self
                .thread_tools
                .read()
                .expect("thread_tools lock poisoned");
            if let Some(tools) = thread_guard.get(thread_id) {
                return tools.get(wire_name).cloned();
            }
        }
        self.tools
            .read()
            .expect("tools lock poisoned")
            .get(wire_name)
            .cloned()
    }

    /// 列出指定 `[[Thread]]` 当前生效的全部工具（按线协议名字典序）。
    pub fn list_tools_for(&self, thread_id: &ThreadId) -> Vec<Arc<dyn Tool>> {
        {
            let thread_guard = self
                .thread_tools
                .read()
                .expect("thread_tools lock poisoned");
            if let Some(tools) = thread_guard.get(thread_id) {
                return tools.values().cloned().collect();
            }
        }
        self.tools
            .read()
            .expect("tools lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// 导出指定 `[[Thread]]` 生效工具集的规范化 `ToolManifestSnapshot`。
    pub fn build_tool_manifest_for(&self, thread_id: &ThreadId) -> ToolManifestSnapshot {
        let tools = self
            .list_tools_for(thread_id)
            .into_iter()
            .map(|t| t.descriptor().clone())
            .collect();
        ToolManifestSnapshot::canonical(1, tools)
    }

    /// 访问当前生效的 `[[DecisionGate]]`（只读访问器，供宿主策略中间件复用）。
    pub fn decision_gate(&self) -> &Arc<dyn DecisionGate> {
        &self.decision_gate
    }

    /// 访问底层 `FactStore`。
    pub fn store(&self) -> &Arc<dyn FactStore> {
        &self.store
    }

    /// 访问底层 `CasStore`。
    pub fn cas(&self) -> &Arc<dyn CasStore> {
        &self.cas
    }

    /// 访问底层 `ExecDriver`。
    pub fn exec_driver(&self) -> &Arc<dyn ExecDriver> {
        &self.exec_driver
    }

    /// 访问内存广播总线。
    pub fn event_bus(&self) -> &EventBus {
        &self.bus
    }

    /// 导出当前所有已注册工具的规范化 `ToolManifestSnapshot`。
    pub fn build_tool_manifest(&self) -> ToolManifestSnapshot {
        let guard = self.tools.read().expect("tools lock poisoned");
        let tools = guard.values().map(|t| t.descriptor().clone()).collect();
        ToolManifestSnapshot::canonical(1, tools)
    }

    /// 按当前线程配置、活动纪元与事实重建请求前缀；供手动 `/compact` 与模型切换交接使用。
    pub async fn project_active_request(
        &self,
        thread_id: &ThreadId,
    ) -> Result<LlmRequest, CoreError> {
        let thread = self.load_thread(thread_id).await?;
        let epoch = self
            .store
            .get_active_epoch(thread_id)
            .await?
            .ok_or_else(|| {
                CoreError::InvalidOperation("thread has no active epoch to compact".into())
            })?;
        let facts = self
            .read_decoded_thread_facts_from(thread_id, epoch.start_seq.saturating_sub(1))
            .await?;
        let config = self.effective_config(thread_id);
        let manifest = self.build_tool_manifest_for(thread_id);
        let active_est = estimate_active_context_tokens(&facts);
        let meter = build_meter(&thread, &config, 0, Some(active_est));
        self.projector
            .project(&thread, &epoch, &facts, &config, &manifest, &meter)
            .await
    }

    /// 在压缩分叉中临时执行单个只读工具：不写 `ToolCallPlanned` / `Completed` 等事实，
    /// 不打开 `[[DecisionGate]]`，不向主线程总线发布增量；写工具在此边界直接拒绝。
    pub async fn execute_ephemeral_tool(
        &self,
        thread_id: &ThreadId,
        tool_call_id: &ToolCallId,
        wire_name: &str,
        arguments_json: &str,
        cancel: CancellationToken,
    ) -> Result<EphemeralToolResult, CoreError> {
        let Some(tool) = self.resolve_tool_for(thread_id, wire_name) else {
            return Ok(EphemeralToolResult {
                is_error: true,
                content: format!("tool `{wire_name}` is not registered"),
                exit_code: None,
                executed: false,
            });
        };
        if tool.descriptor().side_effect != SideEffectClass::ReadOnly {
            return Ok(EphemeralToolResult {
                is_error: true,
                content: format!(
                    "tool `{wire_name}` is not read-only; ephemeral compaction execution only permits read-only tools"
                ),
                exit_code: None,
                executed: false,
            });
        }
        if !tool.supports_ephemeral_read_only() {
            return Ok(EphemeralToolResult {
                is_error: true,
                content: format!(
                    "tool `{wire_name}` is not eligible for ephemeral compaction execution; only pure read-only tools without nested tool/approval/fact capability can opt in"
                ),
                exit_code: None,
                executed: false,
            });
        }
        let arguments: serde_json::Value =
            serde_json::from_str(arguments_json).map_err(|error| {
                CoreError::InvalidOperation(format!("invalid tool arguments: {error}"))
            })?;
        let thread = self.load_thread(thread_id).await?;
        let effective_root = self
            .exec_driver
            .resolve_project_root(thread_id, thread.effective_local_dir())
            .await?;
        let (delta_tx, mut delta_rx) = mpsc::channel::<EphemeralDelta>(64);
        let drain = tokio::spawn(async move { while delta_rx.recv().await.is_some() {} });
        let ctx = ToolExecContext {
            thread_id: thread_id.clone(),
            correlation_id: CorrelationId::from(format!("corr_compaction_{tool_call_id}")),
            tool_call_id: tool_call_id.clone(),
            exec_idempotency_key: IdempotencyKey::from(format!(
                "compaction:{thread_id}:{tool_call_id}"
            )),
            effective_project_root: effective_root,
            exec_driver: Arc::clone(&self.exec_driver),
            cas: Arc::clone(&self.cas),
            delta_tx,
            cancel,
        };
        let outcome = tool.execute(ctx, arguments).await;
        let _ = drain.await;
        match outcome {
            Ok(ToolExecOutput::Completed {
                is_error,
                output,
                exit_code,
            }) => {
                let content = match output {
                    PayloadOrCas::Inline { text } => text,
                    PayloadOrCas::Cas(reference) => {
                        match self.cas.get_bytes(&reference.blake3).await? {
                            Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                            None => format!(
                                "[cas:{} {} bytes preview]\n{}",
                                reference.blake3, reference.byte_len, reference.preview
                            ),
                        }
                    }
                };
                Ok(EphemeralToolResult {
                    is_error,
                    content,
                    exit_code,
                    executed: true,
                })
            }
            Ok(ToolExecOutput::Aborted {
                reason,
                partial_output,
            }) => {
                let partial = partial_output
                    .map(|payload| match payload {
                        PayloadOrCas::Inline { text } => text,
                        PayloadOrCas::Cas(reference) => format!(
                            "[cas:{} {} bytes preview]\n{}",
                            reference.blake3, reference.byte_len, reference.preview
                        ),
                    })
                    .unwrap_or_default();
                Ok(EphemeralToolResult {
                    is_error: true,
                    content: format!("tool `{wire_name}` aborted: {reason:?}\n{partial}"),
                    exit_code: None,
                    executed: true,
                })
            }
            Ok(ToolExecOutput::NeedsDecision(_)) => Ok(EphemeralToolResult {
                is_error: true,
                content: format!(
                    "tool `{wire_name}` requires approval; compaction mode ephemeral tools cannot open a DecisionGate request"
                ),
                exit_code: None,
                executed: true,
            }),
            Err(error) => Ok(EphemeralToolResult {
                is_error: true,
                content: error.to_string(),
                exit_code: None,
                executed: true,
            }),
        }
    }

    /// 启动两阶段无缝重连追赶任务（先订阅实时总线 -> 再拉积压 -> watermark 去重切换）。
    pub fn subscribe_catchup(
        self: &Arc<Self>,
        from_global_seq: u64,
        thread_filter: Option<ThreadId>,
        buffer: usize,
    ) -> mpsc::Receiver<FactEnvelope> {
        self.subscribe_catchup_with_cancel(
            from_global_seq,
            thread_filter,
            buffer,
            CancellationToken::new(),
        )
    }

    /// 启动带协作取消令牌的两阶段无缝重连追赶任务，确保客户端断连时零协程泄漏。
    pub fn subscribe_catchup_with_cancel(
        self: &Arc<Self>,
        from_global_seq: u64,
        thread_filter: Option<ThreadId>,
        buffer: usize,
        cancel: CancellationToken,
    ) -> mpsc::Receiver<FactEnvelope> {
        let (tx, rx) = mpsc::channel(buffer.max(32));
        let store = Arc::clone(&self.store);
        let upcasters = Arc::clone(&self.upcasters);
        let bus = self.bus.clone();
        tokio::spawn(async move {
            let _ = subscribe_with_catchup(
                store,
                upcasters,
                bus,
                from_global_seq,
                thread_filter,
                tx,
                cancel,
            )
            .await;
        });
        rx
    }

    /// 严格遵守「先 `tx.commit()` 后广播」的单条事实提交入口。
    pub async fn commit_fact(&self, cmd: AppendFactCommand) -> Result<AppendReceipt, CoreError> {
        let receipt = self.store.append(cmd).await?;
        if !receipt.was_duplicate {
            self.bus.publish_fact(receipt.envelope.clone());
        }
        Ok(receipt)
    }

    /// 严格遵守「先 `tx.commit()` 后广播」的同事务批量事实提交入口。
    pub async fn commit_batch(
        &self,
        cmds: Vec<AppendFactCommand>,
    ) -> Result<Vec<AppendReceipt>, CoreError> {
        let receipts = self.store.append_batch(cmds).await?;
        for r in &receipts {
            if !r.was_duplicate {
                self.bus.publish_fact(r.envelope.clone());
            }
        }
        Ok(receipts)
    }

    /// 创建新的内部单写者 `[[Thread]]` 并开启初始 `[[ContextEpoch]]`。
    pub async fn create_thread(
        &self,
        req: CreateThreadRequest,
    ) -> Result<ThreadProjection, CoreError> {
        let thread_id = req
            .thread_id
            .unwrap_or_else(|| ThreadId::from(format!("th_{}", Uuid::now_v7())));
        let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
        let now = self.clock.now_ms();

        let create_cmd = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: 0,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: Some(IdempotencyKey::from(format!("create:{}", thread_id))),
            created_at_ms: now,
            payload: Fact::ThreadCreated {
                project_root: req.project_root,
                worktree_path: req.worktree_path,
                parent_thread_id: req.parent_thread_id,
                fork_at_seq: req.fork_at_seq,
                session_id: req.session_id,
                title: req.title,
            },
        };
        let created_receipt = self.commit_fact(create_cmd).await?;

        let rollup = EpochRollup {
            goal: req.initial_goal.unwrap_or_default(),
            ..Default::default()
        };
        self.open_new_epoch(
            &thread_id,
            &correlation_id,
            Some(created_receipt.envelope.fact_id),
            1,
            1,
            rollup,
            None,
            EpochOpenReason::Initial,
        )
        .await?;

        let proj = self
            .store
            .get_thread(&thread_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("thread {thread_id}")))?;
        Ok(proj)
    }

    /// 开启新的 `[[ContextEpoch]]`：将配置与工具清单规范化存入 CAS 得不可变 `[[EpochManifest]]`。
    #[allow(clippy::too_many_arguments)]
    pub async fn open_new_epoch(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        causation_id: Option<FactId>,
        epoch_index: u32,
        start_seq: u64,
        rollup: EpochRollup,
        handoff_cas_ref: Option<CasRef>,
        open_reason: EpochOpenReason,
    ) -> Result<ContextEpochProjection, CoreError> {
        let config = self.effective_config(thread_id);
        let manifest_snap = self.build_tool_manifest_for(thread_id);

        let cfg_bytes = canonical_json_bytes(&config)?;
        let manifest_bytes = canonical_json_bytes(&manifest_snap)?;

        let cfg_ref = self.cas.put_bytes(&cfg_bytes, "application/json").await?;
        let tool_ref = self
            .cas
            .put_bytes(&manifest_bytes, "application/json")
            .await?;

        let ws = self.load_thread(thread_id).await?;
        let epoch_id = EpochId::from(format!("ep_{}", Uuid::now_v7()));
        let cmd = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: ws.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::ContextEpochOpened {
                epoch_id: epoch_id.clone(),
                epoch_index,
                model_id: config.model_id,
                manifest: EpochManifest {
                    harness_config_hash: cfg_ref.blake3,
                    tool_manifest_hash: tool_ref.blake3,
                },
                start_seq,
                handoff_cas_ref,
                rollup,
                open_reason,
            },
        };
        self.commit_fact(cmd).await?;
        self.store
            .get_active_epoch(thread_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("active epoch for {thread_id}")).into())
    }

    /// 压缩当前 `[[ContextEpoch]]` 并在同一事务中开启回水后的新 `[[ContextEpoch]]`。
    #[allow(clippy::too_many_arguments)]
    pub async fn compact_active_epoch(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        strategy: CompactionStrategy,
        handoff_text: &str,
        next_rollup: EpochRollup,
        tokens_before: u64,
        tokens_after: u64,
    ) -> Result<ContextEpochProjection, CoreError> {
        let thread = self.load_thread(thread_id).await?;
        let current = self
            .store
            .get_active_epoch(thread_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("active epoch for {thread_id}")))?;

        let handoff_ref = self
            .cas
            .put_bytes(handoff_text.as_bytes(), "text/markdown")
            .await?;
        let config = self.effective_config(thread_id);
        let manifest_snap = self.build_tool_manifest_for(thread_id);
        let cfg_ref = self
            .cas
            .put_bytes(&canonical_json_bytes(&config)?, "application/json")
            .await?;
        let tool_ref = self
            .cas
            .put_bytes(&canonical_json_bytes(&manifest_snap)?, "application/json")
            .await?;

        let now = self.clock.now_ms();
        let compact_fact_id = FactId::from(format!("f_{}", Uuid::now_v7()));
        let compact_seq = thread.head_thread_seq + 1;
        let open_seq = compact_seq + 1;

        let compact_cmd = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: thread.head_thread_seq,
            fact_id: compact_fact_id.clone(),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: now,
            payload: Fact::ContextEpochCompacted {
                closed_epoch_id: current.epoch_id,
                end_seq: compact_seq,
                strategy,
                handoff_cas_ref: handoff_ref.clone(),
                tokens_before,
                tokens_after,
            },
        };
        let open_cmd = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: compact_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: Some(compact_fact_id),
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: now,
            payload: Fact::ContextEpochOpened {
                epoch_id: EpochId::from(format!("ep_{}", Uuid::now_v7())),
                epoch_index: current.epoch_index + 1,
                model_id: config.model_id,
                manifest: EpochManifest {
                    harness_config_hash: cfg_ref.blake3,
                    tool_manifest_hash: tool_ref.blake3,
                },
                start_seq: open_seq,
                handoff_cas_ref: Some(handoff_ref),
                rollup: next_rollup,
                open_reason: EpochOpenReason::Compacted,
            },
        };

        self.commit_batch(vec![compact_cmd, open_cmd]).await?;
        self.store
            .get_active_epoch(thread_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("active epoch for {thread_id}")).into())
    }

    /// 接纳用户输入：空闲态开启新轮次，`Running` 态排入 steer 队列，`WaitingDecision` / `NeedsRecovery` 拒绝。
    pub async fn submit_input(
        self: &Arc<Self>,
        req: SubmitInputRequest,
    ) -> Result<SubmitInputOutcome, CoreError> {
        self.submit_input_with_lease(req, None).await
    }

    /// 接纳用户输入并绑定轮次级外部租约（例如 Host 同仓写锁，随轮次结束或挂起自动释放）。
    pub async fn submit_input_with_lease(
        self: &Arc<Self>,
        req: SubmitInputRequest,
        turn_lease: Option<TurnLease>,
    ) -> Result<SubmitInputOutcome, CoreError> {
        let content = self
            .payload_or_cas_from_str(&req.content, "text/plain")
            .await?;
        let thread = self.load_thread(&req.thread_id).await?;

        match thread.status {
            ThreadStatus::WaitingDecision => {
                return Err(CoreError::ThreadBlocked {
                    thread_id: req.thread_id,
                    reason: "waiting for pending decision resolution".into(),
                });
            }
            ThreadStatus::NeedsRecovery => {
                return Err(CoreError::ThreadBlocked {
                    thread_id: req.thread_id,
                    reason: "crash recovery indeterminate tool call must be resolved first".into(),
                });
            }
            ThreadStatus::Archived => {
                return Err(CoreError::ThreadBlocked {
                    thread_id: req.thread_id,
                    reason: "thread is archived".into(),
                });
            }
            ThreadStatus::Running => {
                let guard = self
                    .active_turns
                    .lock()
                    .expect("active_turns mutex poisoned");
                if let Some(handle) = guard.get(&req.thread_id) {
                    // ~keep 轮内 steer 规则：不启动第二条并行轮次，投入有序队列等待下一个 StepStarted 边界落盘。
                    handle
                        .steer_queue
                        .lock()
                        .expect("steer_queue mutex poisoned")
                        .push_back(QueuedSteer {
                            content,
                            attachments: req.attachments,
                            source: req.source,
                            idempotency_key: req.idempotency_key,
                        });
                    return Ok(SubmitInputOutcome::QueuedSteer {
                        correlation_id: handle.correlation_id.clone(),
                    });
                }
                return Err(CoreError::ThreadBlocked {
                    thread_id: req.thread_id,
                    reason: "thread marked running without active turn; run reconcile_on_boot"
                        .into(),
                });
            }
            ThreadStatus::Idle | ThreadStatus::BudgetExhausted => {}
        }

        let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
        let (runtime_id, cancel, steer_queue) =
            self.acquire_turn_slot(&req.thread_id, &correlation_id)?;

        let input_cmd = AppendFactCommand {
            thread_id: req.thread_id.clone(),
            expected_thread_seq: thread.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: req.idempotency_key,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::UserInputAccepted {
                content,
                attachments: req.attachments,
                source: req.source,
            },
        };
        if let Err(err) = self.commit_fact(input_cmd).await {
            self.release_turn_slot(&req.thread_id, runtime_id);
            return Err(err);
        }

        let engine = Arc::clone(self);
        let thread_id = req.thread_id;
        let corr_for_task = correlation_id.clone();
        tokio::spawn(async move {
            let _guard = ActiveTurnGuard {
                engine: Arc::clone(&engine),
                thread_id: thread_id.clone(),
                runtime_id,
                _turn_lease: turn_lease,
            };
            if let Err(err) = Arc::clone(&engine)
                .run_turn_loop(
                    thread_id.clone(),
                    corr_for_task.clone(),
                    cancel,
                    steer_queue,
                    None,
                )
                .await
            {
                let _ = engine
                    .finalize_turn_cancelled(
                        &thread_id,
                        &corr_for_task,
                        None,
                        &format!("internal_error: {err}"),
                    )
                    .await;
            }
        });

        Ok(SubmitInputOutcome::TurnStarted { correlation_id })
    }

    /// 等待指定 `[[Thread]]` 当前活跃轮次完全收口（用于测试与无头执行，杜绝轮询休眠）。
    pub async fn wait_turn_idle(&self, thread_id: &ThreadId) {
        let notify = {
            let guard = self
                .active_turns
                .lock()
                .expect("active_turns mutex poisoned");
            guard.get(thread_id).map(|h| Arc::clone(&h.done_notify))
        };
        if let Some(n) = notify {
            n.notified().await;
        }
    }

    /// 协作取消当前运行中的轮次，并等待进程组彻底回收与取消终态落盘。
    pub async fn cancel_turn(&self, thread_id: &ThreadId) -> Result<bool, CoreError> {
        let (cancel, done_notify) = {
            let guard = self
                .active_turns
                .lock()
                .expect("active_turns mutex poisoned");
            match guard.get(thread_id) {
                Some(handle) => (handle.cancel.clone(), Arc::clone(&handle.done_notify)),
                None => return Ok(false),
            }
        };
        cancel.cancel();
        done_notify.notified().await;
        Ok(true)
    }

    /// 物理回退项目文件并追加 `ProjectRewound` 补偿事实，使旧代码验证证据自动标为 `Invalidated`。
    pub async fn rewind_project(
        &self,
        thread_id: &ThreadId,
        target_checkpoint_id: &CheckpointId,
        scope: RewindScope,
    ) -> Result<ProjectDiffSummary, CoreError> {
        if self.has_active_turn(thread_id) {
            return Err(CoreError::ThreadBlocked {
                thread_id: thread_id.clone(),
                reason: "cannot rewind while turn is active".into(),
            });
        }
        let thread = self.load_thread(thread_id).await?;
        let target_anchor = self
            .find_checkpoint_anchor(thread_id, target_checkpoint_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("checkpoint {target_checkpoint_id}")))?;

        let correlation_id = CorrelationId::from(format!("corr_{}", Uuid::now_v7()));
        let pre_ckpt = self
            .capture_and_record_checkpoint(
                thread_id,
                &correlation_id,
                CheckpointReason::PreRewindSafety,
            )
            .await?;

        let effective_root = self
            .exec_driver
            .resolve_project_root(thread_id, thread.effective_local_dir())
            .await?;
        let receipt = self
            .snapshots
            .rewind(SnapshotRewindRequest {
                thread_id: thread_id.clone(),
                effective_project_root: effective_root,
                target_anchor,
                scope: scope.clone(),
            })
            .await?;

        let invalidated_ids = self
            .store
            .get_active_epoch(thread_id)
            .await?
            .map(|ep| {
                ep.rollup
                    .verifications
                    .into_iter()
                    .filter(|v| matches!(v.status, VerificationStatus::Valid))
                    .map(|v| v.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id,
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::ProjectRewound {
                from_checkpoint_id: pre_ckpt,
                to_checkpoint_id: target_checkpoint_id.clone(),
                scope,
                invalidated_verification_ids: invalidated_ids,
                diff_summary: receipt.diff_summary.clone(),
            },
        })
        .await?;

        Ok(receipt.diff_summary)
    }

    /// 启动期崩溃恢复：清扫已过期挂起决策 + 探测未闭合 `ToolCallPlanned` 进入自动闭合或不确定态。
    pub async fn reconcile_on_boot(&self) -> Result<BootReconcileReport, CoreError> {
        let mut report = BootReconcileReport::default();
        let now = self.clock.now_ms();

        // ~keep 过期挂起决策必须以事实收口，绝不永久悬挂。
        let expired = self.store.list_expired_decisions(now).await?;
        for pending in expired {
            let thread = self.load_thread(&pending.thread_id).await?;
            let resolve_fact_id = FactId::from(format!("f_{}", Uuid::now_v7()));
            self.commit_fact(AppendFactCommand {
                thread_id: pending.thread_id.clone(),
                expected_thread_seq: thread.head_thread_seq,
                fact_id: resolve_fact_id.clone(),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: Some(pending.request_fact_id.clone()),
                correlation_id: pending.correlation_id.clone(),
                idempotency_key: Some(IdempotencyKey::from(format!(
                    "expire:{}",
                    pending.decision_token
                ))),
                created_at_ms: now,
                payload: Fact::DecisionResolved {
                    decision_token: pending.decision_token.clone(),
                    tool_call_id: pending.tool_call_id.clone(),
                    outcome: DecisionOutcome::Expired,
                    actor: Some("system:expiry".into()),
                    reason: Some("decision expired before resolution".into()),
                },
            })
            .await?;

            if let Some(ref tc_id) = pending.tool_call_id {
                let wire_name = self.find_tool_wire_name(&pending.thread_id, tc_id).await;
                let latest = self.load_thread(&pending.thread_id).await?;
                self.commit_fact(AppendFactCommand {
                    thread_id: pending.thread_id.clone(),
                    expected_thread_seq: latest.head_thread_seq,
                    fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                    schema_version: CURRENT_FACT_SCHEMA_VERSION,
                    causation_id: Some(resolve_fact_id.clone()),
                    correlation_id: pending.correlation_id.clone(),
                    idempotency_key: Some(IdempotencyKey::from(format!(
                        "abort_expired:{}",
                        pending.decision_token
                    ))),
                    created_at_ms: now,
                    payload: Fact::ToolCallAborted {
                        tool_call_id: tc_id.clone(),
                        wire_name,
                        reason: AbortReason::DecisionExpired,
                        partial_output: None,
                        duration_ms: 0,
                    },
                })
                .await?;
            }
            self.close_suspended_turn_after_decision(
                &pending.thread_id,
                &pending.correlation_id,
                resolve_fact_id,
                pending.tool_call_id.as_ref(),
                AbortReason::DecisionExpired,
                "decision_expired_on_boot",
            )
            .await?;
            report.expired_decisions_closed += 1;
        }

        // ~keep 扫描活跃或待恢复 [[Thread]] 尾部未闭合的 ToolCallPlanned。
        let unclosed_list = self.store.find_unclosed_tool_calls(None).await?;
        for unclosed in unclosed_list {
            let pending_for_thread = self
                .store
                .list_pending_decisions(Some(&unclosed.thread_id))
                .await?;
            if pending_for_thread
                .iter()
                .any(|p| p.tool_call_id.as_ref() == Some(&unclosed.tool_call_id))
            {
                // ~keep 已有未决决策挂在 pending_decisions 中，保持幂等不重复生成恢复请求。
                continue;
            }

            let inspect_key = self
                .latest_attempt_key_for_tool(&unclosed.thread_id, &unclosed.tool_call_id)
                .await?;
            let state = self.exec_driver.inspect(&inspect_key).await?;
            match state {
                ExecInspectState::Completed(receipt) => {
                    let output =
                        materialize_exec_output(&self.exec_driver, &self.cas, &receipt).await?;
                    let thread = self.load_thread(&unclosed.thread_id).await?;
                    self.commit_fact(AppendFactCommand {
                        thread_id: unclosed.thread_id.clone(),
                        expected_thread_seq: thread.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(unclosed.planned_fact.fact_id.clone()),
                        correlation_id: unclosed.planned_fact.correlation_id.clone(),
                        idempotency_key: Some(IdempotencyKey::from(format!(
                            "boot_complete:{}",
                            unclosed.tool_call_id
                        ))),
                        created_at_ms: now,
                        payload: Fact::ToolCallCompleted {
                            tool_call_id: unclosed.tool_call_id,
                            wire_name: unclosed.wire_name,
                            is_error: receipt.exit_code.is_some_and(|c| c != 0),
                            output,
                            exit_code: receipt.exit_code,
                            duration_ms: receipt.duration_ms,
                            recovered: true,
                        },
                    })
                    .await?;
                    report.auto_recovered_completed += 1;
                }
                ExecInspectState::Aborted(receipt) => {
                    let partial =
                        materialize_exec_output(&self.exec_driver, &self.cas, &receipt).await?;
                    let thread = self.load_thread(&unclosed.thread_id).await?;
                    self.commit_fact(AppendFactCommand {
                        thread_id: unclosed.thread_id.clone(),
                        expected_thread_seq: thread.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(unclosed.planned_fact.fact_id.clone()),
                        correlation_id: unclosed.planned_fact.correlation_id.clone(),
                        idempotency_key: Some(IdempotencyKey::from(format!(
                            "boot_abort:{}",
                            unclosed.tool_call_id
                        ))),
                        created_at_ms: now,
                        payload: Fact::ToolCallAborted {
                            tool_call_id: unclosed.tool_call_id,
                            wire_name: unclosed.wire_name,
                            reason: AbortReason::CrashRecoveryAborted,
                            partial_output: Some(partial),
                            duration_ms: receipt.duration_ms,
                        },
                    })
                    .await?;
                    report.auto_recovered_aborted += 1;
                }
                ExecInspectState::Unknown
                    if unclosed.side_effect == SideEffectClass::ReadOnly
                        || unclosed.idempotent_hint =>
                {
                    let thread = self.load_thread(&unclosed.thread_id).await?;
                    self.commit_fact(AppendFactCommand {
                        thread_id: unclosed.thread_id.clone(),
                        expected_thread_seq: thread.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(unclosed.planned_fact.fact_id.clone()),
                        correlation_id: unclosed.planned_fact.correlation_id.clone(),
                        idempotency_key: Some(IdempotencyKey::from(format!(
                            "boot_safe_abort:{}",
                            unclosed.tool_call_id
                        ))),
                        created_at_ms: now,
                        payload: Fact::ToolCallAborted {
                            tool_call_id: unclosed.tool_call_id,
                            wire_name: unclosed.wire_name,
                            reason: AbortReason::CrashRecoveryAborted,
                            partial_output: None,
                            duration_ms: 0,
                        },
                    })
                    .await?;
                    report.auto_recovered_aborted += 1;
                }
                ExecInspectState::Running { .. } | ExecInspectState::Unknown => {
                    // ~keep 非幂等写工具崩溃后严禁盲目重跑，必须落盘不确定态与人工裁决请求（@req:r7）。
                    let probe_ckpt = self
                        .capture_and_record_checkpoint(
                            &unclosed.thread_id,
                            &unclosed.planned_fact.correlation_id,
                            CheckpointReason::CrashRecoveryProbe,
                        )
                        .await
                        .ok();

                    let thread = self.load_thread(&unclosed.thread_id).await?;
                    let indet_fact_id = FactId::from(format!("f_{}", Uuid::now_v7()));
                    self.commit_fact(AppendFactCommand {
                        thread_id: unclosed.thread_id.clone(),
                        expected_thread_seq: thread.head_thread_seq,
                        fact_id: indet_fact_id.clone(),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(unclosed.planned_fact.fact_id.clone()),
                        correlation_id: unclosed.planned_fact.correlation_id.clone(),
                        idempotency_key: Some(IdempotencyKey::from(format!(
                            "boot_indet:{}",
                            unclosed.tool_call_id
                        ))),
                        created_at_ms: now,
                        payload: Fact::ToolCallIndeterminate {
                            tool_call_id: unclosed.tool_call_id.clone(),
                            original_planned_fact_id: unclosed.planned_fact.fact_id.clone(),
                            inspect_summary: format!("exec driver inspect returned {state:?}"),
                            recovery_checkpoint_id: probe_ckpt.clone(),
                        },
                    })
                    .await?;

                    let policy_hash = self
                        .decision_gate
                        .current_policy_hash(&unclosed.thread_id)
                        .await?;
                    let token = DecisionToken::from(format!("dec_rec_{}", Uuid::now_v7()));
                    let latest = self.load_thread(&unclosed.thread_id).await?;
                    self.commit_fact(AppendFactCommand {
                        thread_id: unclosed.thread_id.clone(),
                        expected_thread_seq: latest.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(indet_fact_id),
                        correlation_id: unclosed.planned_fact.correlation_id.clone(),
                        idempotency_key: Some(IdempotencyKey::from(format!(
                            "boot_rec_req:{}",
                            unclosed.tool_call_id
                        ))),
                        created_at_ms: now,
                        payload: Fact::DecisionRequested {
                            decision_token: token,
                            tool_call_id: Some(unclosed.tool_call_id),
                            request_kind: DecisionRequestKind::IndeterminateRecovery,
                            policy_hash,
                            expires_at_ms: now + 7 * 24 * 3600 * 1000,
                            summary: serde_json::json!({
                                "wire_name": unclosed.wire_name,
                                "recovery_checkpoint_id": probe_ckpt,
                                "options": ["mark_completed", "mark_aborted", "replan_after_verify"]
                            }),
                        },
                    })
                    .await?;
                    report.marked_indeterminate += 1;
                }
            }
        }

        Ok(report)
    }

    /// 消费来自客户端的决策裁决：唤醒前强制复核过期、策略哈希与预算，放行后以新尝试序号无损续跑。
    pub async fn resolve_decision(
        self: &Arc<Self>,
        token: &DecisionToken,
        outcome: DecisionOutcome,
        actor: Option<String>,
        reason: Option<String>,
        idempotency_key: Option<IdempotencyKey>,
    ) -> Result<ResolveDecisionOutcome, CoreError> {
        self.resolve_decision_with_lease(token, outcome, actor, reason, idempotency_key, None)
            .await
    }

    /// 消费来自客户端的决策裁决并绑定轮次级外部租约（放行续跑时持续持有直至轮次收口或再次挂起）。
    pub async fn resolve_decision_with_lease(
        self: &Arc<Self>,
        token: &DecisionToken,
        outcome: DecisionOutcome,
        actor: Option<String>,
        reason: Option<String>,
        idempotency_key: Option<IdempotencyKey>,
        turn_lease: Option<TurnLease>,
    ) -> Result<ResolveDecisionOutcome, CoreError> {
        let pending = self
            .store
            .get_pending_decision(token)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("decision token {token}")))?;

        if pending.status != "pending" {
            return Ok(ResolveDecisionOutcome::AlreadyResolved);
        }

        let thread = self.load_thread(&pending.thread_id).await?;
        let current_policy_hash = self
            .decision_gate
            .current_policy_hash(&pending.thread_id)
            .await?;
        let now = self.clock.now_ms();
        let config = self.effective_config(&pending.thread_id);
        let budget_ok = is_budget_remaining(&thread, &config.budget);

        let verification = self
            .decision_gate
            .verify_resume(&pending, &outcome, &current_policy_hash, now, budget_ok)
            .await?;

        match verification {
            ResumeVerification::Expired => {
                let f_id = self
                    .commit_decision_resolved(
                        &pending,
                        DecisionOutcome::Expired,
                        actor,
                        Some("decision expired".into()),
                        idempotency_key,
                    )
                    .await?;
                if let Some(ref tc_id) = pending.tool_call_id {
                    self.commit_aborted_for_decision(
                        &pending.thread_id,
                        tc_id,
                        &pending.correlation_id,
                        f_id.clone(),
                        AbortReason::DecisionExpired,
                    )
                    .await?;
                }
                self.close_suspended_turn_after_decision(
                    &pending.thread_id,
                    &pending.correlation_id,
                    f_id,
                    pending.tool_call_id.as_ref(),
                    AbortReason::DecisionExpired,
                    "decision_expired",
                )
                .await?;
                Ok(ResolveDecisionOutcome::Rejected {
                    status: "expired".into(),
                })
            }
            ResumeVerification::PolicyChanged { expected, actual } => {
                let f_id = self
                    .commit_decision_resolved(
                        &pending,
                        DecisionOutcome::Invalidated {
                            reason: InvalidationReason::PolicyHashChanged { expected, actual },
                        },
                        actor,
                        Some("policy hash changed during suspension".into()),
                        idempotency_key,
                    )
                    .await?;
                if let Some(ref tc_id) = pending.tool_call_id {
                    self.commit_aborted_for_decision(
                        &pending.thread_id,
                        tc_id,
                        &pending.correlation_id,
                        f_id.clone(),
                        AbortReason::DecisionInvalidated,
                    )
                    .await?;
                }
                self.close_suspended_turn_after_decision(
                    &pending.thread_id,
                    &pending.correlation_id,
                    f_id,
                    pending.tool_call_id.as_ref(),
                    AbortReason::DecisionInvalidated,
                    "decision_policy_changed",
                )
                .await?;
                Ok(ResolveDecisionOutcome::Rejected {
                    status: "policy_changed".into(),
                })
            }
            ResumeVerification::BudgetExhausted => {
                let f_id = self
                    .commit_decision_resolved(
                        &pending,
                        DecisionOutcome::Invalidated {
                            reason: InvalidationReason::BudgetExhausted,
                        },
                        actor,
                        Some("budget exhausted before resume".into()),
                        idempotency_key,
                    )
                    .await?;
                let latest = self.load_thread(&pending.thread_id).await?;
                let meter = build_meter(&latest, &config, 0, None);
                self.commit_fact(AppendFactCommand {
                    thread_id: pending.thread_id.clone(),
                    expected_thread_seq: latest.head_thread_seq,
                    fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                    schema_version: CURRENT_FACT_SCHEMA_VERSION,
                    causation_id: Some(f_id),
                    correlation_id: pending.correlation_id.clone(),
                    idempotency_key: None,
                    created_at_ms: now,
                    payload: Fact::BudgetExhausted {
                        reason: FuseTripReason::CostBudgetExceeded,
                        meter,
                    },
                })
                .await?;
                Ok(ResolveDecisionOutcome::Rejected {
                    status: "budget_exhausted".into(),
                })
            }
            ResumeVerification::Denied { reason: deny_msg } => {
                let f_id = self
                    .commit_decision_resolved(
                        &pending,
                        DecisionOutcome::Denied,
                        actor,
                        reason.or(Some(deny_msg)),
                        idempotency_key,
                    )
                    .await?;
                if let Some(ref tc_id) = pending.tool_call_id {
                    self.commit_aborted_for_decision(
                        &pending.thread_id,
                        tc_id,
                        &pending.correlation_id,
                        f_id.clone(),
                        AbortReason::DecisionDenied,
                    )
                    .await?;
                }
                self.close_suspended_turn_after_decision(
                    &pending.thread_id,
                    &pending.correlation_id,
                    f_id,
                    pending.tool_call_id.as_ref(),
                    AbortReason::DecisionDenied,
                    "decision_denied",
                )
                .await?;
                Ok(ResolveDecisionOutcome::Rejected {
                    status: "denied".into(),
                })
            }
            ResumeVerification::RecoveryResolved { resolution } => {
                let f_id = self
                    .commit_decision_resolved(
                        &pending,
                        DecisionOutcome::RecoveryResolved {
                            resolution: resolution.clone(),
                        },
                        actor,
                        reason,
                        idempotency_key,
                    )
                    .await?;
                if let Some(ref tc_id) = pending.tool_call_id {
                    let latest = self.load_thread(&pending.thread_id).await?;
                    let payload = match resolution {
                        RecoveryResolution::MarkCompleted { summary } => Fact::ToolCallCompleted {
                            tool_call_id: tc_id.clone(),
                            wire_name: self.find_tool_wire_name(&pending.thread_id, tc_id).await,
                            is_error: false,
                            output: self.payload_or_cas_from_str(&summary, "text/plain").await?,
                            exit_code: Some(0),
                            duration_ms: 0,
                            recovered: true,
                        },
                        RecoveryResolution::MarkAborted | RecoveryResolution::ReplanAfterVerify => {
                            Fact::ToolCallAborted {
                                tool_call_id: tc_id.clone(),
                                wire_name: self
                                    .find_tool_wire_name(&pending.thread_id, tc_id)
                                    .await,
                                reason: AbortReason::CrashRecoveryAborted,
                                partial_output: None,
                                duration_ms: 0,
                            }
                        }
                    };
                    self.commit_fact(AppendFactCommand {
                        thread_id: pending.thread_id.clone(),
                        expected_thread_seq: latest.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: Some(f_id.clone()),
                        correlation_id: pending.correlation_id.clone(),
                        idempotency_key: None,
                        created_at_ms: now,
                        payload,
                    })
                    .await?;
                }
                self.close_suspended_turn_after_decision(
                    &pending.thread_id,
                    &pending.correlation_id,
                    f_id,
                    pending.tool_call_id.as_ref(),
                    AbortReason::CrashRecoveryAborted,
                    "crash_recovery_closed",
                )
                .await?;
                Ok(ResolveDecisionOutcome::RecoveryApplied)
            }
            ResumeVerification::Approved { grant } => {
                self.commit_decision_resolved(
                    &pending,
                    DecisionOutcome::Approved {
                        grant: grant.clone(),
                    },
                    actor,
                    reason,
                    idempotency_key,
                )
                .await?;

                if let Some(g) = grant {
                    self.exec_driver.apply_grant(g).await?;
                }

                let resume_ctx = self
                    .reconstruct_resume_context(
                        &pending.thread_id,
                        &pending.correlation_id,
                        pending.tool_call_id.as_ref(),
                    )
                    .await?;

                let (runtime_id, cancel, steer_queue) =
                    self.acquire_turn_slot(&pending.thread_id, &pending.correlation_id)?;
                let engine = Arc::clone(self);
                let tid = pending.thread_id.clone();
                let corr = pending.correlation_id.clone();
                tokio::spawn(async move {
                    let _guard = ActiveTurnGuard {
                        engine: Arc::clone(&engine),
                        thread_id: tid.clone(),
                        runtime_id,
                        _turn_lease: turn_lease,
                    };
                    if let Err(err) = Arc::clone(&engine)
                        .run_turn_loop(tid.clone(), corr.clone(), cancel, steer_queue, resume_ctx)
                        .await
                    {
                        let _ = engine
                            .finalize_turn_cancelled(
                                &tid,
                                &corr,
                                None,
                                &format!("internal_error: {err}"),
                            )
                            .await;
                    }
                });

                Ok(ResolveDecisionOutcome::Resumed {
                    correlation_id: pending.correlation_id,
                })
            }
        }
    }

    async fn run_turn_loop(
        self: Arc<Self>,
        thread_id: ThreadId,
        correlation_id: CorrelationId,
        cancel: CancellationToken,
        steer_queue: SteerQueue,
        mut resume_ctx: Option<ResumeContext>,
    ) -> Result<(), CoreError> {
        let turn_started = Instant::now();
        let mut step_index = resume_ctx.as_ref().map_or(0, |r| r.step_index);

        let initial_ckpt = if resume_ctx.is_none() {
            let ckpt = self
                .capture_and_record_checkpoint(
                    &thread_id,
                    &correlation_id,
                    CheckpointReason::TurnStart,
                )
                .await
                .ok();
            let thread = self.load_thread(&thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: thread.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: correlation_id.clone(),
                idempotency_key: None,
                created_at_ms: self.clock.now_ms(),
                payload: Fact::TurnStarted {
                    initial_checkpoint_id: ckpt.clone(),
                },
            })
            .await?;
            ckpt
        } else {
            self.load_thread(&thread_id).await?.last_checkpoint_id
        };

        loop {
            if cancel.is_cancelled() {
                self.finalize_turn_cancelled(
                    &thread_id,
                    &correlation_id,
                    initial_ckpt.as_ref(),
                    "cancelled_before_step",
                )
                .await?;
                return Ok(());
            }

            let planned_calls = if let Some(resume) = resume_ctx.take() {
                resume.planned_calls
            } else {
                // ~keep 在每个 StepStarted 边界将 Running 态 steer 队列落盘为 UserInputAccepted，保证单写者有序性。
                self.drain_steer_queue(&thread_id, &correlation_id, &steer_queue)
                    .await?;

                let mut epoch = self
                    .ensure_active_epoch(&thread_id, &correlation_id, step_index == 0)
                    .await?;
                let thread = self.load_thread(&thread_id).await?;
                self.commit_fact(AppendFactCommand {
                    thread_id: thread_id.clone(),
                    expected_thread_seq: thread.head_thread_seq,
                    fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                    schema_version: CURRENT_FACT_SCHEMA_VERSION,
                    causation_id: None,
                    correlation_id: correlation_id.clone(),
                    idempotency_key: None,
                    created_at_ms: self.clock.now_ms(),
                    payload: Fact::StepStarted {
                        step_index,
                        epoch_id: epoch.epoch_id.clone(),
                    },
                })
                .await?;

                let config = self.effective_config(&thread_id);
                let manifest = self.build_tool_manifest_for(&thread_id);
                let mut facts = self
                    .read_decoded_thread_facts_from(&thread_id, epoch.start_seq.saturating_sub(1))
                    .await?;
                let mut thread_now = self.load_thread(&thread_id).await?;
                let active_est = estimate_active_context_tokens(&facts);
                let mut meter = build_meter(
                    &thread_now,
                    &config,
                    turn_started.elapsed().as_millis() as u64,
                    Some(active_est),
                );
                let mut llm_req = self
                    .projector
                    .project(&thread_now, &epoch, &facts, &config, &manifest, &meter)
                    .await?;

                let guard_opt = self
                    .window_guard
                    .read()
                    .expect("window_guard lock poisoned")
                    .clone();
                if let Some(guard) = guard_opt
                    && let Some(decision) = guard
                        .maybe_compact(
                            &thread_now,
                            &epoch,
                            &facts,
                            &config,
                            &llm_req,
                            cancel.clone(),
                        )
                        .await?
                {
                    epoch = self
                        .compact_active_epoch(
                            &thread_id,
                            &correlation_id,
                            decision.strategy,
                            &decision.handoff_text,
                            decision.next_rollup,
                            decision.tokens_before,
                            decision.tokens_after,
                        )
                        .await?;
                    facts = self
                        .read_decoded_thread_facts_from(
                            &thread_id,
                            epoch.start_seq.saturating_sub(1),
                        )
                        .await?;
                    thread_now = self.load_thread(&thread_id).await?;
                    meter = build_meter(
                        &thread_now,
                        &config,
                        turn_started.elapsed().as_millis() as u64,
                        Some(decision.tokens_after),
                    );
                    llm_req = self
                        .projector
                        .project(&thread_now, &epoch, &facts, &config, &manifest, &meter)
                        .await?;
                }

                let llm_resp = match self
                    .call_provider_with_retries(
                        llm_req,
                        &thread_id,
                        &correlation_id,
                        step_index,
                        &config.budget,
                        &cancel,
                    )
                    .await
                {
                    Ok(resp) => resp,
                    Err(ProviderError::Cancelled) => {
                        self.finalize_turn_cancelled(
                            &thread_id,
                            &correlation_id,
                            initial_ckpt.as_ref(),
                            "cancelled_during_model",
                        )
                        .await?;
                        return Ok(());
                    }
                    Err(ProviderError::Transient(_)) => {
                        self.trip_fuse(
                            &thread_id,
                            &correlation_id,
                            FuseTripReason::MaxRetriesExceeded {
                                count: config.budget.max_provider_retries,
                            },
                            turn_started.elapsed().as_millis() as u64,
                        )
                        .await?;
                        return Ok(());
                    }
                    Err(ProviderError::Fatal(msg)) => {
                        self.finalize_turn_cancelled(
                            &thread_id,
                            &correlation_id,
                            initial_ckpt.as_ref(),
                            &format!("provider_fatal: {msg}"),
                        )
                        .await?;
                        return Ok(());
                    }
                };

                let assistant_text = self
                    .payload_or_cas_from_str(&llm_resp.assistant_text, "text/plain")
                    .await?;
                let reasoning = match &llm_resp.reasoning {
                    Some(r) => Some(self.payload_or_cas_from_str(r, "text/plain").await?),
                    None => None,
                };
                let mut proposals = Vec::with_capacity(llm_resp.tool_calls.len());
                for tc in &llm_resp.tool_calls {
                    proposals.push(PlannedToolProposal {
                        tool_call_id: tc.tool_call_id.clone(),
                        wire_name: tc.wire_name.clone(),
                        arguments: self
                            .payload_or_cas_from_str(&tc.arguments_json, "application/json")
                            .await?,
                    });
                }

                let latest = self.load_thread(&thread_id).await?;
                self.commit_fact(AppendFactCommand {
                    thread_id: thread_id.clone(),
                    expected_thread_seq: latest.head_thread_seq,
                    fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                    schema_version: CURRENT_FACT_SCHEMA_VERSION,
                    causation_id: None,
                    correlation_id: correlation_id.clone(),
                    idempotency_key: None,
                    created_at_ms: self.clock.now_ms(),
                    payload: Fact::LlmCallCommitted {
                        step_index,
                        epoch_id: epoch.epoch_id.clone(),
                        model_id: llm_resp.model_id.clone(),
                        assistant_text,
                        reasoning,
                        tool_calls: proposals,
                        usage: llm_resp.usage.clone(),
                        finish_reason: llm_resp.finish_reason.clone(),
                    },
                })
                .await?;

                let after_thread = self.load_thread(&thread_id).await?;
                let after_meter = build_meter(
                    &after_thread,
                    &config,
                    turn_started.elapsed().as_millis() as u64,
                    Some(llm_resp.usage.input_tokens + llm_resp.usage.output_tokens),
                );
                self.bus.publish_delta(EphemeralDelta::MeterUpdated {
                    thread_id: thread_id.clone(),
                    meter: after_meter,
                });

                if let Some(reason) = check_resource_fuse(
                    &after_thread,
                    &config.budget,
                    turn_started.elapsed().as_millis() as u64,
                ) {
                    self.trip_fuse(
                        &thread_id,
                        &correlation_id,
                        reason,
                        turn_started.elapsed().as_millis() as u64,
                    )
                    .await?;
                    return Ok(());
                }

                if llm_resp.tool_calls.is_empty() {
                    self.commit_step_completed(&thread_id, step_index, false, &correlation_id)
                        .await?;

                    // ~keep OnTurnSettling 外部 Hook 结果必须先落盘 ExtensionFact，再决定是否回馈模型续跑。
                    let settling = self
                        .run_hooks(
                            HookTrigger::OnTurnSettling,
                            &thread_id,
                            &correlation_id,
                            &cancel,
                        )
                        .await?;
                    if settling.abort_turn {
                        self.finalize_turn_cancelled(
                            &thread_id,
                            &correlation_id,
                            initial_ckpt.as_ref(),
                            "hook_aborted_turn",
                        )
                        .await?;
                        return Ok(());
                    }
                    if settling.requires_model_followup || self.has_queued_steer(&steer_queue) {
                        if step_index + 1 >= config.budget.max_steps_per_turn {
                            self.trip_fuse(
                                &thread_id,
                                &correlation_id,
                                FuseTripReason::MaxStepsExceeded,
                                turn_started.elapsed().as_millis() as u64,
                            )
                            .await?;
                            return Ok(());
                        }
                        step_index += 1;
                        continue;
                    }

                    let final_ckpt = self
                        .capture_and_record_checkpoint(
                            &thread_id,
                            &correlation_id,
                            CheckpointReason::TurnEnd,
                        )
                        .await
                        .ok();
                    let final_thread = self.load_thread(&thread_id).await?;
                    self.commit_fact(AppendFactCommand {
                        thread_id: thread_id.clone(),
                        expected_thread_seq: final_thread.head_thread_seq,
                        fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                        schema_version: CURRENT_FACT_SCHEMA_VERSION,
                        causation_id: None,
                        correlation_id: correlation_id.clone(),
                        idempotency_key: None,
                        created_at_ms: self.clock.now_ms(),
                        payload: Fact::TurnCompleted {
                            final_checkpoint_id: final_ckpt,
                            total_steps: step_index + 1,
                        },
                    })
                    .await?;
                    return Ok(());
                }

                if step_index + 1 >= config.budget.max_steps_per_turn {
                    self.trip_fuse(
                        &thread_id,
                        &correlation_id,
                        FuseTripReason::MaxStepsExceeded,
                        turn_started.elapsed().as_millis() as u64,
                    )
                    .await?;
                    return Ok(());
                }

                self.plan_tool_batch(
                    &thread_id,
                    step_index,
                    &correlation_id,
                    &llm_resp.tool_calls,
                )
                .await?
            };

            for planned in planned_calls {
                if cancel.is_cancelled() {
                    self.commit_tool_aborted(
                        &thread_id,
                        &planned,
                        AbortReason::Cancelled,
                        None,
                        0,
                        &correlation_id,
                    )
                    .await?;
                    self.finalize_turn_cancelled(
                        &thread_id,
                        &correlation_id,
                        initial_ckpt.as_ref(),
                        "cancelled_in_tool_batch",
                    )
                    .await?;
                    return Ok(());
                }

                // ~keep ReadOnly 跳过决策门，写/外部副作用经 [[DecisionGate]] 评估（V1 AutoAllowGate 零开销放行）。
                if !planned.already_approved
                    && (planned.side_effect != SideEffectClass::ReadOnly
                        || self.decision_gate.inspects_read_only())
                {
                    let verdict = self
                        .decision_gate
                        .evaluate(GateRequest {
                            thread_id: thread_id.clone(),
                            tool_call_id: Some(planned.tool_call_id.clone()),
                            wire_name: Some(planned.wire_name.clone()),
                            side_effect: planned.side_effect,
                            summary: serde_json::json!({
                                "wire_name": planned.wire_name,
                                "arguments": planned.arguments_json,
                            }),
                        })
                        .await?;
                    match verdict {
                        GateVerdict::Allow { .. } => {}
                        GateVerdict::Deny { reason } => {
                            let partial_output = if reason.trim().is_empty() {
                                None
                            } else {
                                Some(self.payload_or_cas_from_str(&reason, "text/plain").await?)
                            };
                            self.commit_tool_aborted(
                                &thread_id,
                                &planned,
                                AbortReason::DecisionDenied,
                                partial_output,
                                0,
                                &correlation_id,
                            )
                            .await?;
                            continue;
                        }
                        GateVerdict::Suspend(esc) => {
                            self.commit_decision_requested(
                                &thread_id,
                                Some(&planned.tool_call_id),
                                &correlation_id,
                                esc,
                            )
                            .await?;
                            // ~keep 零算力挂起：直接退出协程释放全部运行时资源，等待 DecisionResolved 唤醒。
                            return Ok(());
                        }
                    }
                }

                let started = Instant::now();
                let outcome = self
                    .execute_planned_tool(&thread_id, &planned, &correlation_id, &cancel)
                    .await?;
                let dur_ms = started.elapsed().as_millis() as u64;

                match outcome {
                    ToolExecOutput::Completed {
                        is_error,
                        output,
                        exit_code,
                    } => {
                        let latest = self.load_thread(&thread_id).await?;
                        self.commit_fact(AppendFactCommand {
                            thread_id: thread_id.clone(),
                            expected_thread_seq: latest.head_thread_seq,
                            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                            schema_version: CURRENT_FACT_SCHEMA_VERSION,
                            causation_id: None,
                            correlation_id: correlation_id.clone(),
                            idempotency_key: Some(IdempotencyKey::from(format!(
                                "done:{}:{}",
                                thread_id, planned.tool_call_id
                            ))),
                            created_at_ms: self.clock.now_ms(),
                            payload: Fact::ToolCallCompleted {
                                tool_call_id: planned.tool_call_id.clone(),
                                wire_name: planned.wire_name.clone(),
                                is_error,
                                output,
                                exit_code,
                                duration_ms: dur_ms,
                                recovered: false,
                            },
                        })
                        .await?;

                        let _ = self
                            .run_hooks(
                                HookTrigger::AfterTool {
                                    wire_names: vec![planned.wire_name.clone()],
                                },
                                &thread_id,
                                &correlation_id,
                                &cancel,
                            )
                            .await?;
                    }
                    ToolExecOutput::Aborted {
                        reason,
                        partial_output,
                    } => {
                        self.commit_tool_aborted(
                            &thread_id,
                            &planned,
                            reason,
                            partial_output,
                            dur_ms,
                            &correlation_id,
                        )
                        .await?;
                        if cancel.is_cancelled() {
                            self.finalize_turn_cancelled(
                                &thread_id,
                                &correlation_id,
                                initial_ckpt.as_ref(),
                                "tool_aborted_on_cancel",
                            )
                            .await?;
                            return Ok(());
                        }
                    }
                    ToolExecOutput::NeedsDecision(esc) => {
                        // ~keep ExecDriver 运行中越界升级：同样走零算力挂起，绝不在驱动内反向调 DecisionGate。
                        self.commit_decision_requested(
                            &thread_id,
                            Some(&planned.tool_call_id),
                            &correlation_id,
                            esc,
                        )
                        .await?;
                        return Ok(());
                    }
                }

                let config = self.effective_config(&thread_id);
                let check_thread = self.load_thread(&thread_id).await?;
                if check_thread.consecutive_failures >= config.budget.max_consecutive_failures {
                    self.trip_fuse(
                        &thread_id,
                        &correlation_id,
                        FuseTripReason::ConsecutiveFailuresExceeded {
                            count: check_thread.consecutive_failures,
                        },
                        turn_started.elapsed().as_millis() as u64,
                    )
                    .await?;
                    return Ok(());
                }
            }

            self.commit_step_completed(&thread_id, step_index, true, &correlation_id)
                .await?;
            step_index += 1;
        }
    }

    async fn execute_planned_tool(
        &self,
        thread_id: &ThreadId,
        planned: &PlannedCallState,
        correlation_id: &CorrelationId,
        cancel: &CancellationToken,
    ) -> Result<ToolExecOutput, CoreError> {
        let tool = self.resolve_tool_for(thread_id, &planned.wire_name);
        let Some(tool) = tool else {
            return Ok(ToolExecOutput::Completed {
                is_error: true,
                output: PayloadOrCas::try_inline(format!(
                    "tool `{}` is not registered",
                    planned.wire_name
                ))?,
                exit_code: None,
            });
        };

        let thread = self.load_thread(thread_id).await?;
        let args = planned.arguments_json.clone();

        let effective_root = self
            .exec_driver
            .resolve_project_root(thread_id, thread.effective_local_dir())
            .await?;

        let (delta_tx, mut delta_rx) = mpsc::channel::<EphemeralDelta>(128);
        let bus = self.bus.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(delta) = delta_rx.recv().await {
                bus.publish_delta(delta);
            }
        });

        // ~keep 每次尝试的执行幂等键按 attempt 递增，避免审批放行重跑时命中沙箱旧的 policy_blocked 缓存。
        let exec_key = IdempotencyKey::from(format!(
            "{}:attempt:{}",
            planned.tool_call_id, planned.attempt_no
        ));

        let ctx = ToolExecContext {
            thread_id: thread_id.clone(),
            correlation_id: correlation_id.clone(),
            tool_call_id: planned.tool_call_id.clone(),
            exec_idempotency_key: exec_key,
            effective_project_root: effective_root,
            exec_driver: Arc::clone(&self.exec_driver),
            cas: Arc::clone(&self.cas),
            delta_tx,
            cancel: cancel.clone(),
        };

        let output = match tool.execute(ctx, args).await {
            Ok(out) => out,
            Err(err) => ToolExecOutput::Completed {
                is_error: true,
                output: self
                    .payload_or_cas_from_str(&err.to_string(), "text/plain")
                    .await?,
                exit_code: None,
            },
        };
        let _ = forwarder.await;
        Ok(output)
    }

    async fn plan_tool_batch(
        &self,
        thread_id: &ThreadId,
        step_index: u32,
        correlation_id: &CorrelationId,
        proposals: &[ProviderToolCall],
    ) -> Result<Vec<PlannedCallState>, CoreError> {
        let mut planned = Vec::with_capacity(proposals.len());
        for tc in proposals {
            let desc = self
                .resolve_tool_for(thread_id, &tc.wire_name)
                .map(|t| t.descriptor().clone());
            let (plugin_id, version, side_effect, idempotent_hint) = match desc {
                Some(d) => (d.plugin_id, d.version, d.side_effect, d.idempotent_hint),
                None => (
                    "unknown".into(),
                    "0.0.0".into(),
                    SideEffectClass::ReadOnly,
                    true,
                ),
            };
            let args_payload = self
                .payload_or_cas_from_str(&tc.arguments_json, "application/json")
                .await?;
            let args_val: serde_json::Value =
                serde_json::from_str(&tc.arguments_json).unwrap_or(serde_json::Value::Null);

            let thread = self.load_thread(thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: thread.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: correlation_id.clone(),
                idempotency_key: Some(IdempotencyKey::from(format!(
                    "plan:{}:{}",
                    thread_id, tc.tool_call_id
                ))),
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ToolCallPlanned {
                    step_index,
                    tool_call_id: tc.tool_call_id.clone(),
                    wire_name: tc.wire_name.clone(),
                    plugin_id,
                    tool_version: version,
                    side_effect,
                    idempotent_hint,
                    arguments: args_payload,
                },
            })
            .await?;

            planned.push(PlannedCallState {
                tool_call_id: tc.tool_call_id.clone(),
                wire_name: tc.wire_name.clone(),
                side_effect,
                arguments_json: args_val,
                already_approved: false,
                attempt_no: 1,
            });
        }
        Ok(planned)
    }

    async fn run_hooks(
        &self,
        trigger: HookTrigger,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        cancel: &CancellationToken,
    ) -> Result<HookBatchOutcome, CoreError> {
        let specs: Vec<HookSpec> = self
            .effective_config(thread_id)
            .hooks
            .into_iter()
            .filter(|s| hook_matches(&s.trigger, &trigger))
            .collect();

        let mut outcome = HookBatchOutcome::default();
        if specs.is_empty() {
            return Ok(outcome);
        }

        let thread = self.load_thread(thread_id).await?;
        let ext_type = match trigger {
            HookTrigger::AfterTool { .. } => "after_tool",
            HookTrigger::OnTurnSettling => "on_turn_settling",
            HookTrigger::OnProjectRewound => "on_project_rewound",
        };

        for spec in specs {
            let (delta_tx, mut delta_rx) = mpsc::channel(64);
            let bus = self.bus.clone();
            let fwd = tokio::spawn(async move {
                while let Some(d) = delta_rx.recv().await {
                    bus.publish_delta(d);
                }
            });

            let res = self
                .hooks
                .run_hook(
                    &spec,
                    thread_id,
                    thread.effective_local_dir(),
                    TraceContext {
                        correlation_id: correlation_id.clone(),
                        causation_id: None,
                    },
                    BTreeMap::new(),
                    delta_tx,
                    cancel.clone(),
                )
                .await?;
            let _ = fwd.await;

            let cas_refs = match &res.output {
                PayloadOrCas::Cas(c) => vec![c.clone()],
                PayloadOrCas::Inline { .. } => vec![],
            };
            let latest = self.load_thread(thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: latest.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: correlation_id.clone(),
                idempotency_key: None,
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ExtensionFact {
                    namespace: "hook".into(),
                    ext_type: ext_type.into(),
                    critical: false,
                    cas_refs,
                    data: serde_json::json!({
                        "hook_id": res.hook_id,
                        "succeeded": res.succeeded,
                        "exit_code": res.exit_code,
                        "output": res.output,
                        "duration_ms": res.duration_ms,
                    }),
                },
            })
            .await?;

            if !res.succeeded {
                match spec.on_failure {
                    HookFailureMode::FeedBackToModel => {
                        outcome.requires_model_followup = true;
                    }
                    HookFailureMode::AbortTurn => {
                        outcome.abort_turn = true;
                    }
                    HookFailureMode::RecordOnly => {}
                }
            }
        }

        Ok(outcome)
    }

    async fn call_provider_with_retries(
        &self,
        req: LlmRequest,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        step_index: u32,
        budget: &BudgetPolicy,
        cancel: &CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        let mut attempt = 0u32;
        loop {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            let (delta_tx, mut delta_rx) = mpsc::channel(128);
            let bus = self.bus.clone();
            let auth_tid = thread_id.clone();
            let auth_corr = correlation_id.clone();
            // ~keep 由内核转发协程统一盖上权威路由元信息，保持 LlmRequest 纯函数且防止 Provider 伪造线程归属。
            let fwd = tokio::spawn(async move {
                while let Some(mut d) = delta_rx.recv().await {
                    match &mut d {
                        EphemeralDelta::AssistantTextDelta {
                            thread_id: tid,
                            correlation_id: corr,
                            step_index: step,
                            ..
                        }
                        | EphemeralDelta::ReasoningDelta {
                            thread_id: tid,
                            correlation_id: corr,
                            step_index: step,
                            ..
                        } => {
                            *tid = auth_tid.clone();
                            *corr = auth_corr.clone();
                            *step = step_index;
                        }
                        _ => {}
                    }
                    bus.publish_delta(d);
                }
            });

            let result = self
                .provider
                .complete(req.clone(), delta_tx, cancel.clone())
                .await;
            let _ = fwd.await;

            match result {
                Ok(resp) => return Ok(resp),
                Err(ProviderError::Transient(msg)) => {
                    attempt += 1;
                    if attempt >= budget.max_provider_retries {
                        return Err(ProviderError::Transient(msg));
                    }
                    if !self.retry_base_backoff.is_zero() {
                        let delay = self.retry_base_backoff * (1u32 << (attempt - 1).min(4));
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
                            _ = tokio::time::sleep(delay) => {}
                        }
                    }
                }
                Err(other) => return Err(other),
            }
        }
    }

    async fn drain_steer_queue(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        steer_queue: &SteerQueue,
    ) -> Result<(), CoreError> {
        let drained: Vec<QueuedSteer> = {
            let mut q = steer_queue.lock().expect("steer_queue mutex poisoned");
            q.drain(..).collect()
        };
        for item in drained {
            let thread = self.load_thread(thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: thread.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: correlation_id.clone(),
                idempotency_key: item.idempotency_key,
                created_at_ms: self.clock.now_ms(),
                payload: Fact::UserInputAccepted {
                    content: item.content,
                    attachments: item.attachments,
                    source: item.source,
                },
            })
            .await?;
        }
        Ok(())
    }

    fn has_queued_steer(&self, steer_queue: &SteerQueue) -> bool {
        !steer_queue
            .lock()
            .expect("steer_queue mutex poisoned")
            .is_empty()
    }

    async fn finalize_turn_cancelled(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        initial_ckpt_id: Option<&CheckpointId>,
        reason: &str,
    ) -> Result<(), CoreError> {
        let final_ckpt_id = self
            .capture_and_record_checkpoint(
                thread_id,
                correlation_id,
                CheckpointReason::TurnCancelled,
            )
            .await
            .ok();

        let partial_diff = match (initial_ckpt_id, final_ckpt_id.as_ref()) {
            (Some(from_id), Some(to_id)) => {
                let from_anchor = self.find_checkpoint_anchor(thread_id, from_id).await?;
                let to_anchor = self.find_checkpoint_anchor(thread_id, to_id).await?;
                if let (Some(a), Some(b)) = (from_anchor, to_anchor) {
                    let thread = self.load_thread(thread_id).await?;
                    let root = self
                        .exec_driver
                        .resolve_project_root(thread_id, thread.effective_local_dir())
                        .await?;
                    self.snapshots.diff_summary(&root, &a, &b).await.ok()
                } else {
                    None
                }
            }
            _ => None,
        };

        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::TurnCancelled {
                reason: reason.to_owned(),
                final_checkpoint_id: final_ckpt_id,
                partial_side_effects: partial_diff,
            },
        })
        .await?;
        Ok(())
    }

    async fn trip_fuse(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        reason: FuseTripReason,
        elapsed_ms: u64,
    ) -> Result<(), CoreError> {
        self.close_open_tool_plans_before_fuse(thread_id, correlation_id)
            .await?;
        let latest = self.load_thread(thread_id).await?;
        let config = self.effective_config(thread_id);
        // ~keep 仪表必须按当前活跃纪元估算上下文占用，避免回退到跨纪元累计总 token 造成 ctx 100% 误报。
        let active_context_tokens_est = match self.store.get_active_epoch(thread_id).await? {
            Some(epoch) => {
                let facts = self
                    .read_decoded_thread_facts_from(thread_id, epoch.start_seq.saturating_sub(1))
                    .await?;
                Some(estimate_active_context_tokens(&facts))
            }
            None => None,
        };
        let meter = build_meter(&latest, &config, elapsed_ms, active_context_tokens_est);
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::BudgetExhausted { reason, meter },
        })
        .await?;
        Ok(())
    }

    async fn close_open_tool_plans_before_fuse(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
    ) -> Result<(), CoreError> {
        let facts = self.read_decoded_thread_facts(thread_id).await?;
        let mut closed_ids = std::collections::HashSet::new();
        let mut planned_in_correlation = Vec::new();
        for env in &facts {
            if &env.correlation_id != correlation_id {
                continue;
            }
            match &env.payload {
                Fact::ToolCallCompleted { tool_call_id, .. }
                | Fact::ToolCallAborted { tool_call_id, .. } => {
                    closed_ids.insert(tool_call_id.clone());
                }
                Fact::ToolCallPlanned {
                    tool_call_id,
                    wire_name,
                    ..
                } => planned_in_correlation.push((tool_call_id.clone(), wire_name.clone())),
                _ => {}
            }
        }
        for (tool_call_id, wire_name) in planned_in_correlation {
            if closed_ids.contains(&tool_call_id) {
                continue;
            }
            let latest = self.load_thread(thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: latest.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: correlation_id.clone(),
                idempotency_key: Some(IdempotencyKey::from(format!(
                    "abort_fuse:{}:{}",
                    correlation_id, tool_call_id
                ))),
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ToolCallAborted {
                    tool_call_id,
                    wire_name,
                    reason: AbortReason::Cancelled,
                    partial_output: None,
                    duration_ms: 0,
                },
            })
            .await?;
        }
        Ok(())
    }

    async fn capture_and_record_checkpoint(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        reason: CheckpointReason,
    ) -> Result<CheckpointId, CoreError> {
        let thread = self.load_thread(thread_id).await?;
        let effective_root = self
            .exec_driver
            .resolve_project_root(thread_id, thread.effective_local_dir())
            .await?;
        let parent_anchor = match &thread.last_checkpoint_id {
            Some(cid) => self.find_checkpoint_anchor(thread_id, cid).await?,
            None => None,
        };
        let anchor = self
            .snapshots
            .capture(SnapshotCaptureRequest {
                thread_id: thread_id.clone(),
                effective_project_root: effective_root,
                thread_seq: thread.head_thread_seq + 1,
                parent_anchor,
            })
            .await?;
        let ckpt_id = CheckpointId::from(format!("ckpt_{}", Uuid::now_v7()));
        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::CheckpointRecorded {
                checkpoint_id: ckpt_id.clone(),
                anchor,
                reason,
            },
        })
        .await?;
        Ok(ckpt_id)
    }

    async fn find_checkpoint_anchor(
        &self,
        thread_id: &ThreadId,
        target: &CheckpointId,
    ) -> Result<Option<SnapshotAnchor>, CoreError> {
        let facts = self.read_decoded_thread_facts(thread_id).await?;
        for env in facts.into_iter().rev() {
            if let Fact::CheckpointRecorded {
                checkpoint_id,
                anchor,
                ..
            } = env.payload
                && &checkpoint_id == target
            {
                return Ok(Some(anchor));
            }
        }
        Ok(None)
    }

    async fn ensure_active_epoch(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        check_drift: bool,
    ) -> Result<ContextEpochProjection, CoreError> {
        if let Some(ep) = self.store.get_active_epoch(thread_id).await? {
            if !check_drift {
                return Ok(ep);
            }
            let config = self.effective_config(thread_id);
            let manifest_snap = self.build_tool_manifest_for(thread_id);
            let cur_cfg_hash = blake3::hash(&canonical_json_bytes(&config)?)
                .to_hex()
                .to_string();
            let cur_tool_hash = blake3::hash(&canonical_json_bytes(&manifest_snap)?)
                .to_hex()
                .to_string();

            let open_reason = if ep.model_id != config.model_id
                || ep.manifest.harness_config_hash != cur_cfg_hash
            {
                Some(EpochOpenReason::ModelOrConfigSwitch)
            } else if ep.manifest.tool_manifest_hash != cur_tool_hash {
                Some(EpochOpenReason::ToolManifestChanged)
            } else {
                None
            };

            if let Some(reason) = open_reason {
                let handoff_cas_ref = match &ep.handoff_cas_hash {
                    Some(hash) => {
                        let bytes = self.cas.get_bytes(hash).await?.unwrap_or_default();
                        let (preview, truncated) = utf8_preview(&bytes, CAS_PREVIEW_MAX_BYTES);
                        Some(CasRef {
                            blake3: hash.clone(),
                            byte_len: bytes.len() as u64,
                            preview,
                            content_type: "text/markdown".into(),
                            truncated,
                        })
                    }
                    None => None,
                };
                return self
                    .open_new_epoch(
                        thread_id,
                        correlation_id,
                        None,
                        ep.epoch_index + 1,
                        ep.start_seq,
                        ep.rollup,
                        handoff_cas_ref,
                        reason,
                    )
                    .await;
            }
            return Ok(ep);
        }
        let thread = self.load_thread(thread_id).await?;
        self.open_new_epoch(
            thread_id,
            correlation_id,
            None,
            1,
            thread.head_thread_seq,
            EpochRollup::default(),
            None,
            EpochOpenReason::Initial,
        )
        .await
    }

    async fn commit_step_completed(
        &self,
        thread_id: &ThreadId,
        step_index: u32,
        has_more_work: bool,
        correlation_id: &CorrelationId,
    ) -> Result<(), CoreError> {
        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::StepCompleted {
                step_index,
                has_more_work,
            },
        })
        .await?;
        Ok(())
    }

    async fn commit_tool_aborted(
        &self,
        thread_id: &ThreadId,
        planned: &PlannedCallState,
        reason: AbortReason,
        partial_output: Option<PayloadOrCas>,
        duration_ms: u64,
        correlation_id: &CorrelationId,
    ) -> Result<(), CoreError> {
        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: Some(IdempotencyKey::from(format!(
                "abort:{}:{}",
                thread_id, planned.tool_call_id
            ))),
            created_at_ms: self.clock.now_ms(),
            payload: Fact::ToolCallAborted {
                tool_call_id: planned.tool_call_id.clone(),
                wire_name: planned.wire_name.clone(),
                reason,
                partial_output,
                duration_ms,
            },
        })
        .await?;
        Ok(())
    }

    async fn commit_decision_requested(
        &self,
        thread_id: &ThreadId,
        tool_call_id: Option<&ToolCallId>,
        correlation_id: &CorrelationId,
        esc: EscalationRequest,
    ) -> Result<(), CoreError> {
        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: correlation_id.clone(),
            idempotency_key: Some(IdempotencyKey::from(format!(
                "dec_req:{}",
                esc.decision_token
            ))),
            created_at_ms: self.clock.now_ms(),
            payload: Fact::DecisionRequested {
                decision_token: esc.decision_token,
                tool_call_id: tool_call_id.cloned(),
                request_kind: esc.request_kind,
                policy_hash: esc.policy_hash,
                expires_at_ms: esc.expires_at_ms,
                summary: esc.violation_summary,
            },
        })
        .await?;
        Ok(())
    }

    async fn commit_decision_resolved(
        &self,
        pending: &PendingDecisionProjection,
        outcome: DecisionOutcome,
        actor: Option<String>,
        reason: Option<String>,
        idempotency_key: Option<IdempotencyKey>,
    ) -> Result<FactId, CoreError> {
        let latest = self.load_thread(&pending.thread_id).await?;
        let fact_id = FactId::from(format!("f_{}", Uuid::now_v7()));
        self.commit_fact(AppendFactCommand {
            thread_id: pending.thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: fact_id.clone(),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: Some(pending.request_fact_id.clone()),
            correlation_id: pending.correlation_id.clone(),
            idempotency_key: idempotency_key.or_else(|| {
                Some(IdempotencyKey::from(format!(
                    "dec_res:{}",
                    pending.decision_token
                )))
            }),
            created_at_ms: self.clock.now_ms(),
            payload: Fact::DecisionResolved {
                decision_token: pending.decision_token.clone(),
                tool_call_id: pending.tool_call_id.clone(),
                outcome,
                actor,
                reason,
            },
        })
        .await?;
        Ok(fact_id)
    }

    async fn commit_aborted_for_decision(
        &self,
        thread_id: &ThreadId,
        tool_call_id: &ToolCallId,
        correlation_id: &CorrelationId,
        causation_id: FactId,
        reason: AbortReason,
    ) -> Result<(), CoreError> {
        let wire_name = self.find_tool_wire_name(thread_id, tool_call_id).await;
        let latest = self.load_thread(thread_id).await?;
        self.commit_fact(AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: Some(causation_id),
            correlation_id: correlation_id.clone(),
            idempotency_key: None,
            created_at_ms: self.clock.now_ms(),
            payload: Fact::ToolCallAborted {
                tool_call_id: tool_call_id.clone(),
                wire_name,
                reason,
                partial_output: None,
                duration_ms: 0,
            },
        })
        .await?;
        Ok(())
    }

    async fn close_suspended_turn_after_decision(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
        causation_id: FactId,
        already_closed_tc: Option<&ToolCallId>,
        abort_reason: AbortReason,
        cancel_reason: &str,
    ) -> Result<(), CoreError> {
        let facts = self.read_decoded_thread_facts(thread_id).await?;
        let mut closed_ids = std::collections::HashSet::new();
        if let Some(tc) = already_closed_tc {
            closed_ids.insert(tc.clone());
        }
        let mut turn_already_closed = false;
        let mut planned_in_turn = Vec::new();
        for env in &facts {
            if &env.correlation_id != correlation_id {
                continue;
            }
            match &env.payload {
                Fact::ToolCallCompleted { tool_call_id, .. }
                | Fact::ToolCallAborted { tool_call_id, .. } => {
                    closed_ids.insert(tool_call_id.clone());
                }
                Fact::ToolCallPlanned {
                    tool_call_id,
                    wire_name,
                    ..
                } => {
                    planned_in_turn.push((tool_call_id.clone(), wire_name.clone()));
                }
                Fact::TurnCompleted { .. }
                | Fact::TurnCancelled { .. }
                | Fact::BudgetExhausted { .. } => {
                    turn_already_closed = true;
                }
                _ => {}
            }
        }

        for (tc_id, wire_name) in planned_in_turn {
            if closed_ids.contains(&tc_id) {
                continue;
            }
            let latest = self.load_thread(thread_id).await?;
            self.commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: latest.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: Some(causation_id.clone()),
                correlation_id: correlation_id.clone(),
                idempotency_key: Some(IdempotencyKey::from(format!(
                    "abort_sibling:{}:{}",
                    correlation_id, tc_id
                ))),
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ToolCallAborted {
                    tool_call_id: tc_id,
                    wire_name,
                    reason: abort_reason.clone(),
                    partial_output: None,
                    duration_ms: 0,
                },
            })
            .await?;
        }

        if !turn_already_closed {
            self.finalize_turn_cancelled(thread_id, correlation_id, None, cancel_reason)
                .await?;
        }
        Ok(())
    }

    async fn reconstruct_resume_context(
        &self,
        thread_id: &ThreadId,
        target_correlation_id: &CorrelationId,
        approved_tool_call_id: Option<&ToolCallId>,
    ) -> Result<Option<ResumeContext>, CoreError> {
        let Some(target_tc) = approved_tool_call_id else {
            return Ok(None);
        };
        let facts = self.read_decoded_thread_facts(thread_id).await?;
        let mut prior_requests: u32 = 0;
        let mut closed_ids = std::collections::HashSet::new();
        let mut step_index_found = None;
        let mut planned_in_step = Vec::new();

        for env in &facts {
            if &env.correlation_id != target_correlation_id {
                continue;
            }
            match &env.payload {
                Fact::DecisionRequested {
                    tool_call_id: Some(tc),
                    ..
                } if tc == target_tc => {
                    prior_requests += 1;
                }
                Fact::ToolCallCompleted { tool_call_id, .. }
                | Fact::ToolCallAborted { tool_call_id, .. } => {
                    closed_ids.insert(tool_call_id.clone());
                }
                Fact::ToolCallPlanned {
                    step_index,
                    tool_call_id,
                    wire_name,
                    side_effect,
                    arguments,
                    ..
                } => {
                    if tool_call_id == target_tc {
                        step_index_found = Some(*step_index);
                    }
                    planned_in_step.push((
                        *step_index,
                        tool_call_id.clone(),
                        wire_name.clone(),
                        *side_effect,
                        arguments.clone(),
                    ));
                }
                _ => {}
            }
        }

        let Some(target_step) = step_index_found else {
            return Ok(None);
        };

        let mut remaining = Vec::new();
        for (s_idx, tc_id, wire_name, side_effect, arguments) in planned_in_step {
            if s_idx != target_step || closed_ids.contains(&tc_id) {
                continue;
            }
            let args_text = match &arguments {
                PayloadOrCas::Inline { text } => text.clone(),
                PayloadOrCas::Cas(c) => self
                    .cas
                    .get_bytes(&c.blake3)
                    .await?
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_else(|| c.preview.clone()),
            };
            let args_json: serde_json::Value =
                serde_json::from_str(&args_text).unwrap_or(serde_json::Value::Null);
            let is_target = &tc_id == target_tc;
            remaining.push(PlannedCallState {
                tool_call_id: tc_id,
                wire_name,
                side_effect,
                arguments_json: args_json,
                already_approved: is_target,
                // ~keep 放行后执行幂等键按尝试序号递增（attempt = prior_requests + 1），不重写 ToolCallPlanned。
                attempt_no: if is_target { prior_requests + 1 } else { 1 },
            });
        }

        Ok(Some(ResumeContext {
            step_index: target_step,
            planned_calls: remaining,
        }))
    }

    async fn latest_attempt_key_for_tool(
        &self,
        thread_id: &ThreadId,
        tool_call_id: &ToolCallId,
    ) -> Result<IdempotencyKey, CoreError> {
        let facts = self.read_decoded_thread_facts(thread_id).await?;
        let mut prior_decisions = 0u32;
        for env in facts {
            if let Fact::DecisionResolved {
                tool_call_id: Some(tc),
                outcome: DecisionOutcome::Approved { .. },
                ..
            } = env.payload
                && &tc == tool_call_id
            {
                prior_decisions += 1;
            }
        }
        Ok(IdempotencyKey::from(format!(
            "{}:attempt:{}",
            tool_call_id,
            prior_decisions + 1
        )))
    }

    async fn find_tool_wire_name(&self, thread_id: &ThreadId, tool_call_id: &ToolCallId) -> String {
        if let Ok(facts) = self.read_decoded_thread_facts(thread_id).await {
            for env in facts.into_iter().rev() {
                if let Fact::ToolCallPlanned {
                    tool_call_id: tc,
                    wire_name,
                    ..
                } = env.payload
                    && &tc == tool_call_id
                {
                    return wire_name;
                }
            }
        }
        "unknown".into()
    }

    async fn read_decoded_thread_facts(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Vec<FactEnvelope>, CoreError> {
        self.read_decoded_thread_facts_from(thread_id, 0).await
    }

    async fn read_decoded_thread_facts_from(
        &self,
        thread_id: &ThreadId,
        after_thread_seq: u64,
    ) -> Result<Vec<FactEnvelope>, CoreError> {
        let mut after = after_thread_seq;
        let mut out = Vec::new();
        loop {
            let page = self.store.read_thread_facts(thread_id, after, 512).await?;
            if page.is_empty() {
                break;
            }
            for raw in page {
                after = raw.thread_seq;
                out.push(self.upcasters.decode(raw)?);
            }
        }
        Ok(out)
    }

    async fn payload_or_cas_from_str(
        &self,
        text: &str,
        content_type: &str,
    ) -> Result<PayloadOrCas, CoreError> {
        if text.len() <= CAS_INLINE_THRESHOLD_BYTES {
            Ok(PayloadOrCas::Inline {
                text: text.to_owned(),
            })
        } else {
            let cas_ref = self.cas.put_bytes(text.as_bytes(), content_type).await?;
            Ok(PayloadOrCas::Cas(cas_ref))
        }
    }

    async fn load_thread(&self, thread_id: &ThreadId) -> Result<ThreadProjection, CoreError> {
        self.store
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| StorageError::NotFound(format!("thread {thread_id}")).into())
    }

    fn has_active_turn(&self, thread_id: &ThreadId) -> bool {
        self.active_turns
            .lock()
            .expect("active_turns mutex poisoned")
            .contains_key(thread_id)
    }

    fn acquire_turn_slot(
        &self,
        thread_id: &ThreadId,
        correlation_id: &CorrelationId,
    ) -> Result<(TurnRuntimeId, CancellationToken, SteerQueue), CoreError> {
        let mut guard = self
            .active_turns
            .lock()
            .expect("active_turns mutex poisoned");
        if guard.contains_key(thread_id) {
            return Err(CoreError::ThreadBlocked {
                thread_id: thread_id.clone(),
                reason: "thread already has an active writer".into(),
            });
        }
        let runtime_id = TurnRuntimeId(self.next_runtime_id.fetch_add(1, Ordering::Relaxed));
        let cancel = CancellationToken::new();
        let steer_queue = Arc::new(Mutex::new(VecDeque::new()));
        let done_notify = Arc::new(Notify::new());
        guard.insert(
            thread_id.clone(),
            ActiveTurnHandle {
                runtime_id,
                correlation_id: correlation_id.clone(),
                cancel: cancel.clone(),
                steer_queue: Arc::clone(&steer_queue),
                done_notify,
            },
        );
        Ok((runtime_id, cancel, steer_queue))
    }

    fn release_turn_slot(&self, thread_id: &ThreadId, runtime_id: TurnRuntimeId) {
        let mut guard = self
            .active_turns
            .lock()
            .expect("active_turns mutex poisoned");
        if let Some(h) = guard.get(thread_id)
            && h.runtime_id == runtime_id
            && let Some(removed) = guard.remove(thread_id)
        {
            removed.done_notify.notify_waiters();
        }
    }
}

#[derive(Default)]
struct HookBatchOutcome {
    requires_model_followup: bool,
    abort_turn: bool,
}

fn hook_matches(spec: &HookTrigger, event: &HookTrigger) -> bool {
    match (spec, event) {
        (HookTrigger::OnTurnSettling, HookTrigger::OnTurnSettling) => true,
        (HookTrigger::OnProjectRewound, HookTrigger::OnProjectRewound) => true,
        (
            HookTrigger::AfterTool { wire_names },
            HookTrigger::AfterTool {
                wire_names: current,
            },
        ) => {
            wire_names.is_empty()
                || current
                    .iter()
                    .any(|name| wire_names.iter().any(|w| w == name || w == "*"))
        }
        _ => false,
    }
}

fn is_budget_remaining(thread: &ThreadProjection, budget: &BudgetPolicy) -> bool {
    if let Some(max_tokens) = budget.max_total_tokens
        && thread.total_input_tokens + thread.total_output_tokens >= max_tokens
    {
        return false;
    }
    if let Some(max_cost) = budget.max_cost_micros
        && thread.total_cost_micros >= max_cost
    {
        return false;
    }
    true
}

fn check_resource_fuse(
    thread: &ThreadProjection,
    budget: &BudgetPolicy,
    elapsed_ms: u64,
) -> Option<FuseTripReason> {
    if let Some(max_tokens) = budget.max_total_tokens
        && thread.total_input_tokens + thread.total_output_tokens >= max_tokens
    {
        return Some(FuseTripReason::TokenBudgetExceeded);
    }
    if let Some(max_cost) = budget.max_cost_micros
        && thread.total_cost_micros >= max_cost
    {
        return Some(FuseTripReason::CostBudgetExceeded);
    }
    if elapsed_ms >= budget.max_wall_time_ms {
        return Some(FuseTripReason::MaxWallTimeExceeded);
    }
    None
}

fn canonicalize_json(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted: BTreeMap<&String, serde_json::Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k, canonicalize_json(v));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(canonicalize_json).collect())
        }
        other => other.clone(),
    }
}

fn canonical_json_bytes<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, CoreError> {
    let val =
        serde_json::to_value(value).map_err(|e| CoreError::InvalidOperation(e.to_string()))?;
    serde_json::to_vec(&canonicalize_json(&val))
        .map_err(|e| CoreError::InvalidOperation(e.to_string()))
}

fn estimate_active_context_tokens(facts: &[FactEnvelope]) -> u64 {
    let mut last_usage_idx: Option<usize> = None;
    let mut base_tokens: u64 = 0;
    for (idx, env) in facts.iter().enumerate() {
        if let Fact::LlmCallCommitted { usage, .. } = &env.payload
            && usage.input_tokens > 0
        {
            last_usage_idx = Some(idx);
            base_tokens = usage.input_tokens + usage.output_tokens;
        }
    }
    let tail_start = last_usage_idx.map_or(0, |i| i + 1);
    let mut tail_chars: usize = 0;
    for env in &facts[tail_start..] {
        match &env.payload {
            Fact::UserInputAccepted { content, .. } => {
                tail_chars += content.text_or_preview().chars().count();
            }
            Fact::LlmCallCommitted { assistant_text, .. } => {
                tail_chars += assistant_text.text_or_preview().chars().count();
            }
            Fact::ToolCallCompleted { output, .. } => {
                tail_chars += output.text_or_preview().chars().count();
            }
            Fact::ToolCallAborted {
                partial_output: Some(p),
                ..
            } => {
                tail_chars += p.text_or_preview().chars().count();
            }
            _ => {}
        }
    }
    base_tokens + (tail_chars as u64).div_ceil(3)
}

fn build_meter(
    thread: &ThreadProjection,
    config: &HarnessConfigSnapshot,
    elapsed_ms: u64,
    active_context_tokens_est: Option<u64>,
) -> ResourceMeter {
    let budget = &config.budget;
    let total_tokens = thread.total_input_tokens + thread.total_output_tokens;
    let context_window_limit = config
        .extensions
        .get("xylitol.providers")
        .and_then(|v| v.get("context_window"))
        .and_then(|v| v.as_u64());
    ResourceMeter {
        total_input_tokens: thread.total_input_tokens,
        total_output_tokens: thread.total_output_tokens,
        total_cached_tokens: thread.total_cached_tokens,
        total_cost_micros: thread.total_cost_micros,
        active_context_tokens_est: active_context_tokens_est.unwrap_or(total_tokens),
        context_window_limit,
        elapsed_ms,
        remaining_cost_micros: budget
            .max_cost_micros
            .map(|limit| limit.saturating_sub(thread.total_cost_micros)),
        remaining_tokens: budget
            .max_total_tokens
            .map(|limit| limit.saturating_sub(total_tokens)),
    }
}
