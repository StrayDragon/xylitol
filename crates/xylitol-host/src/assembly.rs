//! 私有 `rutis` 0.25 组合根装配层：所有 `rutis` 类型严格封锁在此模块内部，绝不向外泄漏。

use crate::auth::{FrameTicketStore, InviteStore};
use crate::codemode::RunCodeTool;
use crate::compaction_runtime::HostCompactionToolRuntime;
use crate::js_tools::JsToolRegistry;
use crate::plugin_mount::{
    ControlPlane, FiberSummary, MountDirective, PluginCapabilityKind, PluginListTool,
    PluginMountDescriptor, PluginMountManager, PluginMountTool, PluginToolResolver,
};
use crate::primitives::{HostPrimitives, TouchedFileEvent};
use crate::protocol::McpServerStatus;
use crate::protocol::PendingThreadSwitch;
use crate::sensors::{
    ContextDeltaEnvelope, ContextSensor, ContextSensorRunner, DeltaAction, FileDriftSensor,
    GitStateSensor, McpContextSensor, RulesDeltaSensor, SkillIndexSensor, SurfaceStateSensor,
    TimeContextSensor,
};
use crate::surface::SurfaceTool;
use crate::telemetry::{
    LocalDebugTelemetrySink, TelemetryProjectorDecorator, TelemetryProviderDecorator,
    TelemetrySink, WireRequestPreviewer,
};
use crate::transport::PresenceRegistry;
use crate::write_guard::ProjectWriteCoordinator;
use async_trait::async_trait;
use rutis::host::CtxHost;
use rutis::{Ctx, Plugin};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use xylitol_core::*;
use xylitol_providers::{
    COMPACTION_AUDIT_CAS_KEY, COMPACTION_METADATA_KEY, DefaultWindowGuard, EpochProjector,
    ModelCatalog, ProviderAvailability, ProviderRouter, ProvidersConfigFile,
    SharedCompactionPolicy, SharedCompactionRuntime, SharedCompactionToolRuntime,
    apply_reasoning_effort_override, configured_reasoning_effort, default_policy,
    shared_compaction_runtime, unavailable_provider_hint,
};
use xylitol_sdk::*;
use xylitol_storage::{DefaultSnapshotDriver, FtsCatchUpProjector, SqliteStorage};

/// 运行时工具指导增量使用的 `Fact::ExtensionFact.ext_type`。
pub const TOOL_GUIDANCE_EXT_TYPE: &str = "tool_guidance";
/// 有界内存暂存登记表的最大条目数。
const MAX_STAGED_ATTACHMENT_ENTRIES: usize = 512;

/// Host 装配与运行错误（不含任何 `rutis` 内部错误类型泄漏）。
#[derive(Debug, Error)]
pub enum HostError {
    #[error("host assembly failed: {0}")]
    Assembly(String),
    #[error("host transport error: {0}")]
    Transport(String),
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("host sensor error: {0}")]
    Sensor(String),
    #[error("plugin mount error: {0}")]
    PluginMount(String),
}

/// 已就绪 MCP 工具的纯数据描述（零 `xylitol-mcp` 类型泄漏）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpBridgeToolSpec {
    pub server_id: String,
    pub tool_name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

/// MCP 工具调用的纯数据错误载荷（零 `rmcp` / `xylitol-mcp` 类型泄漏）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpBridgeError {
    pub code: String,
    pub server_id: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_metadata_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_code: Option<i64>,
}

/// 供 `xylitol-mcp` 挂载的极薄只读状态与 Turn 边界上下文增量桥（零 `rmcp` 类型泄漏）。
#[async_trait]
pub trait McpHostBridge: Send + Sync {
    /// 返回全部已配置 MCP Server 的当前状态摘要（无配置时返回空表）。
    fn statuses(&self) -> Vec<McpServerStatus>;

    /// 在新轮次入口（非 `Running` 态 steer）计算幂等 `McpContextDelta`；无需注入时返回 `None`。
    fn next_context_delta(
        &self,
        last_injected_rev: u64,
        last_injected_hash: Option<&str>,
        user_input: &str,
    ) -> Option<serde_json::Value>;

    /// 启动后台 MCP Server 非阻塞预热（由 `HostRuntime::boot` 装配完成后统一调用）。
    fn start_warmup(&self) {}

    /// 有界等待后台 MCP Server 预热离开 `Connecting` 态（供 `xylitol print --wait-mcp` 使用）。
    fn wait_settled(
        &self,
        _timeout: Duration,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async {})
    }

    /// 返回当前已就绪 Server 的完整工具目录（未实现时为空表）。
    fn ready_tool_catalog(&self) -> Vec<McpBridgeToolSpec> {
        Vec::new()
    }

    /// 调用已就绪 Server 上的工具；默认实现返回 `UNKNOWN_SERVER`。
    async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, McpBridgeError> {
        let _ = (tool_name, arguments);
        Err(McpBridgeError {
            code: "UNKNOWN_SERVER".into(),
            server_id: server_id.to_owned(),
            message: format!("mcp server `{server_id}` not found"),
            status_code: None,
            resource_metadata_url: None,
            rpc_code: None,
        })
    }
}

/// 纯 SDK 扩展插槽：由组合根按需注入 Provider、Projector、工具与执行边界实现。
#[derive(Default)]
pub struct HostExtensions {
    pub provider: Option<Arc<dyn ModelProvider>>,
    pub projector: Option<Arc<dyn ContextProjector>>,
    pub window_guard: Option<Arc<dyn ContextWindowGuard>>,
    pub catalog: Option<Arc<ModelCatalog>>,
    pub exec_driver: Option<Arc<dyn ExecDriver>>,
    pub decision_gate: Option<Arc<dyn DecisionGate>>,
    pub hooks: Option<Arc<dyn HookRunner>>,
    pub upcasters: Option<Arc<UpcasterRegistry>>,
    pub clock: Option<Arc<dyn Clock>>,
    pub tools: Vec<Arc<dyn Tool>>,
    pub mcp_bridge: Option<Arc<dyn McpHostBridge>>,
    pub plugin_mount: Option<Arc<PluginMountManager>>,
    pub sensors: Vec<Arc<dyn ContextSensor>>,
    pub js_tools: Option<Arc<JsToolRegistry>>,
    pub telemetry_sinks: Vec<Arc<dyn TelemetrySink>>,
    pub wire_request_previewer: Option<WireRequestPreviewer>,
    /// 与 Provider 共享的延迟绑定 CAS 槽位，存储打开后填充真实 `CasStore`。
    pub provider_cas_slot: Option<Arc<OnceLock<Arc<dyn CasStore>>>>,
    /// 外部压缩策略插件；缺省使用 `xylitol.compaction.prefix_fork`。
    pub compaction_policy: Option<SharedCompactionPolicy>,
    /// 宿主共享的压缩执行器；缺省由 Provider 与默认策略装配。
    pub compaction_runtime: Option<SharedCompactionRuntime>,
    /// 延迟绑定内核的临时只读工具运行时槽位，由宿主装配后填充。
    pub compaction_engine_slot: Option<Arc<OnceLock<Arc<CoreEngine>>>>,
}

/// Host 启动配置。
pub struct HostConfig {
    /// 单全局 SQLite WAL + CAS 根目录（如 `~/.xylitol`，测试注入 `TempDir`）。
    pub data_dir: PathBuf,
    /// 默认配置单快照。
    pub default_config: HarnessConfigSnapshot,
    /// 外部可插拔扩展集合（零 `rutis` 类型）。
    pub extensions: HostExtensions,
    /// 内存广播环形缓冲容量。
    pub fact_bus_capacity: usize,
    pub delta_bus_capacity: usize,
    pub retry_base_backoff: Duration,
    /// 运行时保留的 Provider 配置单（含合并后的预设与用户 YAML）。
    pub providers_config: Arc<ProvidersConfigFile>,
    /// 各 Provider 的可用性（缺 Key 的 Provider 记录原因而不阻断启动）。
    pub provider_availability: BTreeMap<String, ProviderAvailability>,
    /// 是否启用默认本地调试遥测 Sink；`default_config.extensions["telemetry"].local_debug` 可覆盖。
    pub local_debug_telemetry: bool,
    /// 本地调试遥测是否同时记录脱敏线协议预览；`default_config.extensions["telemetry"].include_wire_request` 可覆盖。
    pub include_wire_request: bool,
}

impl HostConfig {
    /// 构造默认 V1 配置（裸奔直通 `DirectLocalExecutor` + `AutoAllowGate`）。
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            default_config: HarnessConfigSnapshot {
                schema_version: 1,
                profile_name: "neutral".into(),
                model_id: "unconfigured".into(),
                context_mode: ContextEvolutionMode::Neutral,
                budget: BudgetPolicy::default(),
                hooks: vec![],
                extensions: BTreeMap::new(),
            },
            extensions: HostExtensions::default(),
            fact_bus_capacity: 1024,
            delta_bus_capacity: 2048,
            retry_base_backoff: Duration::from_millis(100),
            providers_config: Arc::new(ProvidersConfigFile::default()),
            provider_availability: BTreeMap::new(),
            local_debug_telemetry: true,
            include_wire_request: true,
        }
    }

    /// 以已合并的配置单装配宽松 `ProviderRouter`、默认快照与窗口守卫。
    pub fn configure_providers<F>(
        &mut self,
        cfg: ProvidersConfigFile,
        model_override: Option<&str>,
        catalog: Arc<ModelCatalog>,
        env_lookup: F,
    ) -> Result<(), HostError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let model_id = model_override
            .or(cfg.default_model.as_deref())
            .unwrap_or("unconfigured");
        let resolved = cfg
            .resolve_model(model_id, &catalog)
            .map_err(|e| HostError::Assembly(e.to_string()))?;
        let cas_slot: Arc<OnceLock<Arc<dyn CasStore>>> = Arc::new(OnceLock::new());
        let router = ProviderRouter::from_config_lenient_with_cas_slot(
            &cfg,
            Arc::clone(&catalog),
            env_lookup,
            Arc::clone(&cas_slot),
        )
        .map_err(|e| HostError::Assembly(e.to_string()))?;
        self.provider_availability = router.availability().clone();
        let router = Arc::new(router);
        let router_for_preview = Arc::clone(&router);
        self.extensions.wire_request_previewer = Some(Arc::new(move |req: &LlmRequest| {
            router_for_preview.preview_wire_request(req)
        }));
        let router: Arc<dyn ModelProvider> = router;
        let (compaction_runtime, _compaction_engine_slot) =
            if let Some(runtime) = self.extensions.compaction_runtime.clone() {
                (runtime, self.extensions.compaction_engine_slot.clone())
            } else {
                let slot = self
                    .extensions
                    .compaction_engine_slot
                    .clone()
                    .unwrap_or_else(|| Arc::new(OnceLock::new()));
                let tool_runtime: SharedCompactionToolRuntime =
                    Arc::new(HostCompactionToolRuntime::new(Arc::clone(&slot)));
                let policy = self
                    .extensions
                    .compaction_policy
                    .clone()
                    .unwrap_or_else(default_policy);
                let runtime =
                    shared_compaction_runtime(Arc::clone(&router), policy, Some(tool_runtime));
                self.extensions.compaction_engine_slot = Some(Arc::clone(&slot));
                (runtime, Some(slot))
            };
        let guard: Arc<dyn ContextWindowGuard> = Arc::new(ProviderWindowGuardAdapter {
            guard: DefaultWindowGuard::with_runtime(
                Arc::clone(&compaction_runtime),
                Arc::clone(&catalog),
            ),
            cas_slot: Some(Arc::clone(&cas_slot)),
        });
        self.default_config = resolved.snapshot;
        self.apply_telemetry_extension_overrides();
        self.extensions.provider = Some(router);
        self.extensions.window_guard = Some(guard);
        self.extensions.catalog = Some(catalog);
        self.extensions.provider_cas_slot = Some(cas_slot);
        self.providers_config = Arc::new(cfg);
        Ok(())
    }

    fn apply_telemetry_extension_overrides(&mut self) {
        if let Some(local_debug) = telemetry_extension_flag(&self.default_config, "local_debug") {
            self.local_debug_telemetry = local_debug;
        }
        if let Some(include_wire) =
            telemetry_extension_flag(&self.default_config, "include_wire_request")
        {
            self.include_wire_request = include_wire;
        }
    }

    /// 从扁平 YAML 配置单装配 `ProviderRouter`、默认 `HarnessConfigSnapshot` 与 OT2 `ContextWindowGuard`。
    pub fn configure_providers_yaml<F>(
        &mut self,
        yaml: &str,
        model_override: Option<&str>,
        catalog: Arc<ModelCatalog>,
        env_lookup: F,
    ) -> Result<(), HostError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let cfg = ProvidersConfigFile::from_yaml_str(yaml)
            .map_err(|e| HostError::Assembly(e.to_string()))?;
        self.configure_providers(cfg, model_override, catalog, env_lookup)
    }

    /// 返回默认模型所属 Provider 缺 Key 时的可复制指引；可用时返回 `None`。
    pub fn default_model_unavailable_hint(&self) -> Option<String> {
        let model_id = self.default_config.model_id.as_str();
        let provider = self
            .providers_config
            .model_routes()
            .get(model_id)
            .cloned()
            .unwrap_or_else(|| self.providers_config.default_provider.clone());
        let availability = self.provider_availability.get(&provider)?;
        unavailable_provider_hint(&provider, availability)
    }
}

struct ProviderWindowGuardAdapter {
    guard: DefaultWindowGuard,
    cas_slot: Option<Arc<OnceLock<Arc<dyn CasStore>>>>,
}

#[async_trait]
impl ContextWindowGuard for ProviderWindowGuardAdapter {
    async fn maybe_compact(
        &self,
        thread: &ThreadProjection,
        epoch: &ContextEpochProjection,
        facts: &[FactEnvelope],
        config: &HarnessConfigSnapshot,
        req: &LlmRequest,
        cancel: CancellationToken,
    ) -> Result<Option<CompactionDecision>, CoreError> {
        let mut plan = self
            .guard
            .evaluate_and_compact(thread, epoch, facts, config, req, cancel)
            .await?;
        if let Some(plan) = plan.as_mut()
            && let Some(audit) = plan.compaction_audit.take()
        {
            let bytes = serde_json::to_vec(&audit).map_err(|error| {
                CoreError::InvalidOperation(format!("serialize compaction audit: {error}"))
            })?;
            if let Some(cas) = self.cas_slot.as_ref().and_then(|slot| slot.get()).cloned() {
                let audit_ref = cas
                    .put_bytes(&bytes, "application/json")
                    .await
                    .map_err(CoreError::Storage)?;
                plan.next_rollup.extensions.insert(
                    COMPACTION_AUDIT_CAS_KEY.into(),
                    serde_json::json!(audit_ref.blake3),
                );
                if let Some(serde_json::Value::Object(metadata)) =
                    plan.next_rollup.extensions.get_mut(COMPACTION_METADATA_KEY)
                {
                    metadata.insert("audit_cas_ref".into(), serde_json::json!(audit_ref.blake3));
                }
            }
        }
        Ok(plan.map(|p| CompactionDecision {
            strategy: p.strategy,
            handoff_text: p.handoff_text,
            next_rollup: p.next_rollup,
            tokens_before: p.tokens_before,
            tokens_after: p.tokens_after,
        }))
    }
}

/// 占位模型提供方：未注入真实 Provider 时安全报错，防止静默误调用。
struct UnconfiguredProvider;

#[async_trait]
impl ModelProvider for UnconfiguredProvider {
    fn provider_id(&self) -> &str {
        "unconfigured"
    }

    async fn complete(
        &self,
        _req: LlmRequest,
        _delta_tx: mpsc::Sender<EphemeralDelta>,
        _cancel: CancellationToken,
    ) -> Result<LlmResponse, ProviderError> {
        Err(ProviderError::Fatal(
            "no ModelProvider configured in HostExtensions".into(),
        ))
    }
}

struct StorageService {
    storage: Arc<SqliteStorage>,
    snapshots: Arc<DefaultSnapshotDriver>,
    fts_projector: Arc<FtsCatchUpProjector>,
}

struct SeamsService {
    exec_driver: Arc<dyn ExecDriver>,
    decision_gate: Arc<dyn DecisionGate>,
    hooks: Arc<dyn HookRunner>,
}

struct ExtensionSlotsService {
    provider: Arc<dyn ModelProvider>,
    projector: Option<Arc<dyn ContextProjector>>,
    window_guard: Option<Arc<dyn ContextWindowGuard>>,
    catalog: Arc<ModelCatalog>,
    upcasters: Arc<UpcasterRegistry>,
    clock: Arc<dyn Clock>,
    tools: Vec<Arc<dyn Tool>>,
    provider_cas_slot: Option<Arc<OnceLock<Arc<dyn CasStore>>>>,
}

struct CoreEngineService {
    engine: Arc<CoreEngine>,
    boot_report: BootReconcileReport,
}

struct StoragePlugin {
    data_dir: PathBuf,
}

impl Plugin for StoragePlugin {
    type Deps = ();

    async fn apply(&self, ctx: &Ctx, _: ()) -> rutis::Result {
        let storage = Arc::new(
            SqliteStorage::open(&self.data_dir).map_err(|e| rutis::Error::msg(e.to_string()))?,
        );
        let snapshots = Arc::new(DefaultSnapshotDriver::new(
            storage.clone(),
            storage.paths().tmp_dir.clone(),
        ));
        let fts_projector = Arc::new(FtsCatchUpProjector::new(storage.clone()));
        ctx.provide(StorageService {
            storage,
            snapshots,
            fts_projector,
        })?;
        Ok(())
    }
}

struct SeamsPlugin {
    exec_driver: Option<Arc<dyn ExecDriver>>,
    decision_gate: Option<Arc<dyn DecisionGate>>,
    hooks: Option<Arc<dyn HookRunner>>,
}

impl Plugin for SeamsPlugin {
    type Deps = Arc<StorageService>;

    async fn apply(&self, ctx: &Ctx, storage: Arc<StorageService>) -> rutis::Result {
        let cas: Arc<dyn CasStore> = storage.storage.clone();
        let exec_driver = self
            .exec_driver
            .clone()
            .unwrap_or_else(|| Arc::new(DirectLocalExecutor::new(Arc::clone(&cas))));
        let decision_gate = self
            .decision_gate
            .clone()
            .unwrap_or_else(|| Arc::new(AutoAllowGate::default()));
        let hooks = self.hooks.clone().unwrap_or_else(|| {
            Arc::new(DefaultHookRunner::new(
                Arc::clone(&exec_driver),
                Arc::clone(&cas),
            ))
        });
        ctx.provide(SeamsService {
            exec_driver,
            decision_gate,
            hooks,
        })?;
        Ok(())
    }
}

struct ExtensionsPlugin {
    provider: Arc<dyn ModelProvider>,
    projector: Option<Arc<dyn ContextProjector>>,
    window_guard: Option<Arc<dyn ContextWindowGuard>>,
    catalog: Arc<ModelCatalog>,
    upcasters: Arc<UpcasterRegistry>,
    clock: Arc<dyn Clock>,
    tools: Vec<Arc<dyn Tool>>,
    provider_cas_slot: Option<Arc<OnceLock<Arc<dyn CasStore>>>>,
}

impl Plugin for ExtensionsPlugin {
    type Deps = ();

    async fn apply(&self, ctx: &Ctx, _: ()) -> rutis::Result {
        ctx.provide(ExtensionSlotsService {
            provider: Arc::clone(&self.provider),
            projector: self.projector.clone(),
            window_guard: self.window_guard.clone(),
            catalog: Arc::clone(&self.catalog),
            upcasters: Arc::clone(&self.upcasters),
            clock: Arc::clone(&self.clock),
            tools: self.tools.clone(),
            provider_cas_slot: self.provider_cas_slot.clone(),
        })?;
        Ok(())
    }
}

struct CoreEnginePlugin {
    default_config: HarnessConfigSnapshot,
    fact_bus_capacity: usize,
    delta_bus_capacity: usize,
    retry_base_backoff: Duration,
    telemetry_sinks: Vec<Arc<dyn TelemetrySink>>,
    wire_request_previewer: Option<WireRequestPreviewer>,
    local_debug_telemetry: bool,
    include_wire_request: bool,
}

impl Plugin for CoreEnginePlugin {
    type Deps = (
        Arc<StorageService>,
        Arc<SeamsService>,
        Arc<ExtensionSlotsService>,
    );

    async fn apply(&self, ctx: &Ctx, (storage, seams, exts): Self::Deps) -> rutis::Result {
        if let Some(slot) = &exts.provider_cas_slot {
            let cas: Arc<dyn CasStore> = storage.storage.clone();
            let _ = slot.set(cas);
        }
        let base_projector: Arc<dyn ContextProjector> =
            exts.projector.clone().unwrap_or_else(|| {
                Arc::new(EpochProjector::new(
                    storage.storage.clone(),
                    Arc::clone(&exts.catalog),
                ))
            });
        let projector: Arc<dyn ContextProjector> =
            Arc::new(TelemetryProjectorDecorator::new(base_projector));

        let mut sinks: Vec<Arc<dyn TelemetrySink>> = self.telemetry_sinks.clone();
        let local_sink: Option<Arc<LocalDebugTelemetrySink>> = if self.local_debug_telemetry {
            let cas: Arc<dyn CasStore> = storage.storage.clone();
            let sink = Arc::new(LocalDebugTelemetrySink::new(
                cas,
                Arc::clone(&exts.clock),
                self.include_wire_request,
            ));
            sinks.push(Arc::clone(&sink) as Arc<dyn TelemetrySink>);
            Some(sink)
        } else {
            None
        };
        let provider: Arc<dyn ModelProvider> = Arc::new(TelemetryProviderDecorator::new(
            Arc::clone(&exts.provider),
            Arc::clone(&exts.clock),
            self.wire_request_previewer.clone(),
            sinks,
        ));
        let engine = CoreEngine::new(CoreDependencies {
            store: storage.storage.clone(),
            cas: storage.storage.clone(),
            snapshots: storage.snapshots.clone(),
            exec_driver: Some(Arc::clone(&seams.exec_driver)),
            decision_gate: Some(Arc::clone(&seams.decision_gate)),
            provider,
            projector: Some(projector),
            hooks: Some(Arc::clone(&seams.hooks)),
            upcasters: Some(Arc::clone(&exts.upcasters)),
            clock: Some(Arc::clone(&exts.clock)),
            default_config: self.default_config.clone(),
            fact_bus_capacity: self.fact_bus_capacity,
            delta_bus_capacity: self.delta_bus_capacity,
            retry_base_backoff: self.retry_base_backoff,
        });
        if let Some(local_sink) = &local_sink {
            local_sink.bind_engine(&engine);
        }

        if let Some(guard) = &exts.window_guard {
            engine.set_window_guard(Arc::clone(guard));
        }

        for tool in &exts.tools {
            engine.register_tool(Arc::clone(tool));
        }

        let boot_report = engine
            .reconcile_on_boot()
            .await
            .map_err(|e| rutis::Error::msg(e.to_string()))?;

        // ~keep 启动期完成一次 FTS5 追平，确保上次退出前未及索引的事实立即可搜。
        let _ = storage.fts_projector.catch_up_once().await;

        ctx.provide(CoreEngineService {
            engine,
            boot_report,
        })?;
        Ok(())
    }
}

/// 已装配完成的 Host 运行时句柄（对外完全零 `rutis` 类型泄漏）。
pub struct HostRuntime {
    root_ctx: Mutex<Option<Ctx>>,
    engine: Arc<CoreEngine>,
    storage: Arc<SqliteStorage>,
    fts_projector: Arc<FtsCatchUpProjector>,
    write_coordinator: ProjectWriteCoordinator,
    boot_report: BootReconcileReport,
    mcp_bridge: Option<Arc<dyn McpHostBridge>>,
    plugin_mount: Arc<PluginMountManager>,
    sensors: Arc<ContextSensorRunner>,
    host_primitives: Arc<HostPrimitives>,
    js_tools: Arc<JsToolRegistry>,
    boot_mounts: Vec<(PluginMountDescriptor, Arc<dyn Tool>)>,
    clock: Arc<dyn Clock>,
    invites: Arc<InviteStore>,
    frame_tickets: Arc<FrameTicketStore>,
    presence: Arc<PresenceRegistry>,
    providers_config: Arc<ProvidersConfigFile>,
    provider_availability: BTreeMap<String, ProviderAvailability>,
    catalog: Arc<ModelCatalog>,
    provider: Arc<dyn ModelProvider>,
    compaction_runtime: SharedCompactionRuntime,
    pending_switches: Mutex<HashMap<ThreadId, PendingThreadSwitch>>,
    restored_threads: Mutex<HashSet<ThreadId>>,
    staged_attachments: Mutex<VecDeque<(String, String)>>,
}

impl HostRuntime {
    /// 通过 `rutis` 0.25 依赖图拓扑顺序装配并启动 Host 运行时。
    pub async fn boot(config: HostConfig) -> Result<Self, HostError> {
        let handle = tokio::runtime::Handle::try_current()
            .map_err(|e| HostError::Assembly(format!("tokio runtime required: {e}")))?;
        let root_ctx = Ctx::root_with(handle);

        let HostConfig {
            data_dir,
            default_config,
            extensions,
            fact_bus_capacity,
            delta_bus_capacity,
            retry_base_backoff,
            providers_config,
            provider_availability,
            local_debug_telemetry,
            include_wire_request,
        } = config;
        let local_debug_telemetry = telemetry_extension_flag(&default_config, "local_debug")
            .unwrap_or(local_debug_telemetry);
        let include_wire_request =
            telemetry_extension_flag(&default_config, "include_wire_request")
                .unwrap_or(include_wire_request);
        let HostExtensions {
            provider,
            projector,
            window_guard,
            catalog,
            exec_driver,
            decision_gate,
            hooks,
            upcasters,
            clock,
            tools,
            mcp_bridge,
            plugin_mount,
            sensors: extra_sensors,
            js_tools,
            telemetry_sinks,
            wire_request_previewer,
            provider_cas_slot,
            compaction_policy,
            compaction_runtime,
            compaction_engine_slot,
        } = extensions;
        let mcp_bridge = mcp_bridge;
        let clock = clock.unwrap_or_else(|| Arc::new(SystemClock));
        let invites_dir = data_dir.clone();
        let invites = Arc::new(
            InviteStore::open(&invites_dir, Arc::clone(&clock))
                .map_err(|e| HostError::Assembly(format!("open invite store: {e}")))?,
        );
        let frame_tickets = Arc::new(FrameTicketStore::new(Arc::clone(&clock)));
        let presence = Arc::new(PresenceRegistry::new());
        let catalog = catalog.unwrap_or_else(|| Arc::new(ModelCatalog::builtin()));
        let catalog_for_runtime = Arc::clone(&catalog);
        let provider_for_runtime = provider.unwrap_or_else(|| Arc::new(UnconfiguredProvider));
        let (compaction_runtime, compaction_engine_slot) = if let Some(runtime) = compaction_runtime
        {
            (runtime, compaction_engine_slot)
        } else {
            let slot = compaction_engine_slot.unwrap_or_else(|| Arc::new(OnceLock::new()));
            let tool_runtime: SharedCompactionToolRuntime =
                Arc::new(HostCompactionToolRuntime::new(Arc::clone(&slot)));
            let policy = compaction_policy.unwrap_or_else(default_policy);
            (
                shared_compaction_runtime(
                    Arc::clone(&provider_for_runtime),
                    policy,
                    Some(tool_runtime),
                ),
                Some(slot),
            )
        };
        let upcasters = upcasters.unwrap_or_else(|| Arc::new(UpcasterRegistry::new()));

        let manager = plugin_mount.unwrap_or_else(|| Arc::new(PluginMountManager::new()));
        let file_drift = Arc::new(FileDriftSensor::new());
        let drift_recorder = Arc::clone(&file_drift);
        let host_primitives = Arc::new(HostPrimitives::new().with_touched_file_recorder(Arc::new(
            move |event: TouchedFileEvent| {
                drift_recorder.record_touched_file(
                    &event.thread_id,
                    event.rel_path,
                    event.baseline_cas_ref,
                    event.stat_mtime_ns,
                    event.stat_len,
                    event.content_hash,
                );
            },
        )));
        let diagnostics_ctx = root_ctx.clone();
        manager.set_diagnostics_provider(Arc::new(move || {
            let diagnostics = diagnostics_ctx.diagnostics();
            diagnostics
                .plugins
                .into_iter()
                .map(|plugin| FiberSummary {
                    name: plugin.row.unwrap_or(plugin.name),
                    state: format!("{:?}", plugin.state).to_lowercase(),
                })
                .collect()
        }));

        let mut boot_tools = tools;
        boot_tools.push(Arc::new(PluginListTool::new(Arc::clone(&manager))));
        boot_tools.push(Arc::new(PluginMountTool::new(Arc::clone(&manager))));
        let mut boot_mounts: Vec<(PluginMountDescriptor, Arc<dyn Tool>)> = Vec::new();
        for tool in &boot_tools {
            let descriptor = tool.descriptor();
            if !manager.has_tool_entry(
                &descriptor.plugin_id,
                &descriptor.version,
                &descriptor.wire_name,
            ) {
                let mount = PluginMountDescriptor {
                    plugin_id: descriptor.plugin_id.clone(),
                    version: descriptor.version.clone(),
                    kind: PluginCapabilityKind::Tool,
                    control_plane: ControlPlane::HumanOnly,
                    default_enabled: true,
                    description: descriptor.description.clone(),
                };
                manager.register_tool(mount.clone(), Arc::clone(tool))?;
                boot_mounts.push((mount, Arc::clone(tool)));
            } else {
                let existing = manager
                    .catalog()
                    .into_iter()
                    .find(|entry| {
                        entry.kind == PluginCapabilityKind::Tool
                            && entry.plugin_id == descriptor.plugin_id
                            && entry.version == descriptor.version
                    })
                    .unwrap_or_else(|| PluginMountDescriptor {
                        plugin_id: descriptor.plugin_id.clone(),
                        version: descriptor.version.clone(),
                        kind: PluginCapabilityKind::Tool,
                        control_plane: ControlPlane::HumanOnly,
                        default_enabled: true,
                        description: descriptor.description.clone(),
                    });
                boot_mounts.push((existing, Arc::clone(tool)));
            }
        }

        let mut sensors: Vec<Arc<dyn ContextSensor>> = vec![
            Arc::clone(&file_drift) as Arc<dyn ContextSensor>,
            Arc::new(GitStateSensor::new()),
            Arc::new(TimeContextSensor::new()),
            Arc::new(RulesDeltaSensor::new()),
            Arc::new(SurfaceStateSensor::new()),
        ];
        if !extra_sensors
            .iter()
            .any(|sensor| sensor.id() == crate::sensors::SKILL_INDEX_EXT_TYPE)
        {
            sensors.push(Arc::new(SkillIndexSensor::from_env()));
        }
        sensors.extend(extra_sensors);
        if let Some(bridge) = &mcp_bridge {
            sensors.push(Arc::new(McpContextSensor::new(Arc::clone(bridge))));
        }
        for sensor in &sensors {
            if !manager.has_plugin(sensor.id(), PluginCapabilityKind::Sensor) {
                manager.register_sensor(PluginMountDescriptor {
                    plugin_id: sensor.id().to_owned(),
                    version: "1.0.0".into(),
                    kind: PluginCapabilityKind::Sensor,
                    control_plane: ControlPlane::HumanOnly,
                    default_enabled: true,
                    description: format!("built-in context sensor `{}`", sensor.id()),
                })?;
            }
        }
        let sensor_runner = Arc::new(ContextSensorRunner::new(
            sensors,
            Some(Arc::clone(&manager)),
        ));

        let storage_fiber = root_ctx.plugin(StoragePlugin { data_dir });
        let seams_fiber = root_ctx.plugin(SeamsPlugin {
            exec_driver,
            decision_gate,
            hooks,
        });
        let exts_fiber = root_ctx.plugin(ExtensionsPlugin {
            provider: Arc::clone(&provider_for_runtime),
            projector,
            window_guard,
            catalog,
            upcasters,
            clock: Arc::clone(&clock),
            tools: boot_tools,
            provider_cas_slot: provider_cas_slot.clone(),
        });
        let core_fiber = root_ctx.plugin(CoreEnginePlugin {
            default_config,
            fact_bus_capacity,
            delta_bus_capacity,
            retry_base_backoff,
            telemetry_sinks,
            wire_request_previewer,
            local_debug_telemetry,
            include_wire_request,
        });

        storage_fiber
            .await
            .map_err(|e| HostError::Assembly(format!("storage plugin failed: {e}")))?;
        seams_fiber
            .await
            .map_err(|e| HostError::Assembly(format!("seams plugin failed: {e}")))?;
        exts_fiber
            .await
            .map_err(|e| HostError::Assembly(format!("extensions plugin failed: {e}")))?;
        core_fiber
            .await
            .map_err(|e| HostError::Assembly(format!("core plugin failed: {e}")))?;

        let storage_svc = root_ctx
            .get::<StorageService>()
            .ok_or_else(|| HostError::Assembly("StorageService missing after boot".into()))?;
        let core_svc = root_ctx
            .get::<CoreEngineService>()
            .ok_or_else(|| HostError::Assembly("CoreEngineService missing after boot".into()))?;
        if let Some(slot) = &compaction_engine_slot {
            let _ = slot.set(Arc::clone(&core_svc.engine));
        }

        manager.set_audit_sink(
            storage_svc.storage.clone(),
            core_svc.engine.event_bus().clone(),
            Arc::clone(&clock),
        );

        let js_tools = js_tools.unwrap_or_else(|| {
            Arc::new(JsToolRegistry::with_home_tools_dir(default_home_tools_dir()))
        });
        js_tools
            .reload_local(None)
            .map_err(|err| HostError::Assembly(format!("load js tools: {err}")))?;
        let surface_tool: Arc<dyn Tool> = Arc::new(SurfaceTool::new(Arc::clone(&core_svc.engine)));
        let surface_descriptor = surface_tool.descriptor().clone();
        let surface_mount = PluginMountDescriptor {
            plugin_id: surface_descriptor.plugin_id.clone(),
            version: surface_descriptor.version.clone(),
            kind: PluginCapabilityKind::Tool,
            control_plane: ControlPlane::HumanOnly,
            default_enabled: true,
            description: surface_descriptor.description.clone(),
        };
        if !manager.has_tool_entry(
            &surface_descriptor.plugin_id,
            &surface_descriptor.version,
            &surface_descriptor.wire_name,
        ) {
            manager.register_tool(surface_mount.clone(), Arc::clone(&surface_tool))?;
        }
        core_svc.engine.register_tool(Arc::clone(&surface_tool));
        boot_mounts.push((surface_mount, Arc::clone(&surface_tool)));
        let js_adapters = js_tools.register_into_plugin_mount(
            &manager,
            Arc::clone(&host_primitives),
            Some(Arc::clone(&core_svc.engine)),
        )?;
        let static_tools = static_run_code_tools(&core_svc.engine, &js_tools);
        let run_code = Arc::new(RunCodeTool::new(
            Arc::clone(&core_svc.engine),
            mcp_bridge.clone(),
            static_tools,
        ));
        let run_code_tool: Arc<dyn Tool> = run_code.clone();
        let run_code_descriptor = run_code.descriptor();
        if !manager.has_tool_entry(
            &run_code_descriptor.plugin_id,
            &run_code_descriptor.version,
            &run_code_descriptor.wire_name,
        ) {
            manager.register_tool(
                PluginMountDescriptor {
                    plugin_id: run_code_descriptor.plugin_id.clone(),
                    version: run_code_descriptor.version.clone(),
                    kind: PluginCapabilityKind::Tool,
                    control_plane: ControlPlane::HumanOnly,
                    default_enabled: true,
                    description: run_code_descriptor.description.clone(),
                },
                Arc::clone(&run_code_tool),
            )?;
        }
        let factory_engine = Arc::clone(&core_svc.engine);
        let factory_mcp = mcp_bridge.clone();
        manager.set_run_code_factory(Arc::new(move |descriptors| {
            Arc::new(RunCodeTool::new(
                Arc::clone(&factory_engine),
                factory_mcp.clone(),
                descriptors,
            )) as Arc<dyn Tool>
        }));
        let boot_wire_names: BTreeSet<String> = boot_mounts
            .iter()
            .map(|(_, tool)| tool.descriptor().wire_name.clone())
            .collect();
        for (mount, adapter) in &js_adapters {
            if mount.default_enabled && !boot_wire_names.contains(&adapter.descriptor().wire_name) {
                core_svc.engine.register_tool(Arc::clone(adapter));
            }
        }
        core_svc.engine.register_tool(Arc::clone(&run_code_tool));
        for (mount, tool) in &boot_mounts {
            manager.register_tool(mount.clone(), Arc::clone(tool))?;
            core_svc.engine.register_tool(Arc::clone(tool));
        }

        if let Some(bridge) = &mcp_bridge {
            bridge.start_warmup();
        }

        Ok(Self {
            root_ctx: Mutex::new(Some(root_ctx)),
            engine: Arc::clone(&core_svc.engine),
            storage: Arc::clone(&storage_svc.storage),
            fts_projector: Arc::clone(&storage_svc.fts_projector),
            write_coordinator: ProjectWriteCoordinator::new(),
            boot_report: core_svc.boot_report.clone(),
            mcp_bridge,
            plugin_mount: manager,
            sensors: sensor_runner,
            host_primitives,
            js_tools,
            boot_mounts,
            clock,
            invites,
            frame_tickets,
            presence,
            providers_config,
            provider_availability,
            catalog: catalog_for_runtime,
            provider: provider_for_runtime,
            compaction_runtime,
            pending_switches: Mutex::new(HashMap::new()),
            restored_threads: Mutex::new(HashSet::new()),
            staged_attachments: Mutex::new(VecDeque::new()),
        })
    }

    /// 运行时保留的 Provider 配置单。
    pub fn providers_config(&self) -> &Arc<ProvidersConfigFile> {
        &self.providers_config
    }

    /// 返回各 Provider 的可用性（缺 Key 原因为 `MissingApiKey`）。
    pub fn provider_availability(&self) -> &BTreeMap<String, ProviderAvailability> {
        &self.provider_availability
    }

    /// 运行时保留的模型目录。
    pub fn catalog(&self) -> &Arc<ModelCatalog> {
        &self.catalog
    }

    /// 当前装配的模型 Provider（交接摘要失败时调用方自行降级）。
    pub fn provider(&self) -> &Arc<dyn ModelProvider> {
        &self.provider
    }

    /// 返回宿主共享的压缩执行器；自动窗口守卫、手动 `/compact` 与模型切换交接共用。
    pub fn compaction_runtime(&self) -> &SharedCompactionRuntime {
        &self.compaction_runtime
    }

    /// 登记某主体经 `cas.put` 暂存的对象哈希，供受限主体提交时校验归属。
    pub fn record_staged_attachment(&self, blake3: &str, actor_id: &str) {
        let mut staged = self
            .staged_attachments
            .lock()
            .expect("staged_attachments lock poisoned");
        staged.retain(|(hash, actor)| !(hash == blake3 && actor == actor_id));
        staged.push_back((blake3.to_owned(), actor_id.to_owned()));
        while staged.len() > MAX_STAGED_ATTACHMENT_ENTRIES {
            staged.pop_front();
        }
    }

    /// 判断对象哈希是否由指定主体暂存且仍在有界登记表内。
    pub fn is_attachment_staged_by(&self, blake3: &str, actor_id: &str) -> bool {
        self.staged_attachments
            .lock()
            .expect("staged_attachments lock poisoned")
            .iter()
            .any(|(hash, actor)| hash == blake3 && actor == actor_id)
    }

    /// 将一次线程级模型切换排入下轮次边界生效队列。
    pub fn queue_pending_switch(&self, thread_id: ThreadId, switch: PendingThreadSwitch) {
        self.pending_switches
            .lock()
            .expect("pending_switches lock poisoned")
            .insert(thread_id, switch);
    }

    /// 以尾部 `context.delta:tool_guidance` 追加运行时工具指导，不修改同纪元前缀。
    pub async fn append_tool_guidance(
        &self,
        thread_id: &ThreadId,
        key: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<(), HostError> {
        let rendered_text = text.into();
        let envelope = ContextDeltaEnvelope {
            key: key.into(),
            action: DeltaAction::Update,
            content_hash: blake3::hash(rendered_text.as_bytes()).to_hex().to_string(),
            rendered_text,
            meta: Some(serde_json::json!({ "ext_type": TOOL_GUIDANCE_EXT_TYPE })),
        };
        let latest = self
            .engine
            .store()
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| HostError::Assembly(format!("thread {thread_id} not found")))?;
        self.engine
            .commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: latest.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
                idempotency_key: None,
                created_at_ms: self.clock.now_ms(),
                payload: Fact::ExtensionFact {
                    namespace: "context.delta".into(),
                    ext_type: TOOL_GUIDANCE_EXT_TYPE.into(),
                    critical: false,
                    cas_refs: vec![],
                    data: serde_json::to_value(&envelope)
                        .map_err(|err| HostError::Assembly(err.to_string()))?,
                },
            })
            .await?;
        Ok(())
    }

    /// 取出并移除线程的待生效切换。
    pub fn take_pending_switch(&self, thread_id: &ThreadId) -> Option<PendingThreadSwitch> {
        self.pending_switches
            .lock()
            .expect("pending_switches lock poisoned")
            .remove(thread_id)
    }

    /// 标记线程已完成本会话的模型配置恢复/应用。
    pub fn mark_thread_restored(&self, thread_id: &ThreadId) {
        self.restored_threads
            .lock()
            .expect("restored_threads lock poisoned")
            .insert(thread_id.clone());
    }

    /// 解析目标模型的生效配置；`profile_name` 可覆盖模型配置的默认 Profile。
    pub fn resolve_target_config(
        &self,
        model_id: &str,
        profile_name: Option<&str>,
    ) -> Result<xylitol_providers::ResolvedModelConfig, HostError> {
        self.resolve_target_config_with_effort(model_id, profile_name, None)
    }

    /// 解析目标模型的生效配置，并校验叠加可选的思考强度档位。
    pub fn resolve_target_config_with_effort(
        &self,
        model_id: &str,
        profile_name: Option<&str>,
        reasoning_effort: Option<&str>,
    ) -> Result<xylitol_providers::ResolvedModelConfig, HostError> {
        let known = self.providers_config.models.contains_key(model_id)
            || self.providers_config.default_model.as_deref() == Some(model_id)
            || self.catalog.get(model_id).is_some();
        if !known {
            return Err(HostError::Assembly(format!(
                "unknown model `{model_id}`; check providers config or model catalog"
            )));
        }
        let cfg = match profile_name {
            Some(profile) => {
                let mut cfg = (*self.providers_config).clone();
                cfg.models.entry(model_id.to_owned()).or_default().profile =
                    Some(profile.to_owned());
                cfg
            }
            None => (*self.providers_config).clone(),
        };
        let mut resolved = cfg
            .resolve_model(model_id, &self.catalog)
            .map_err(|err| HostError::Assembly(err.to_string()))?;
        if let Some(level) = reasoning_effort.map(str::trim).filter(|s| !s.is_empty()) {
            let allowed = self
                .providers_config
                .resolve_model_reasoning_levels(model_id, &self.catalog);
            if allowed.is_empty() {
                return Err(HostError::Assembly(format!(
                    "invalid: model `{model_id}` does not support reasoning_effort"
                )));
            }
            if !allowed.iter().any(|candidate| candidate == level) {
                return Err(HostError::Assembly(format!(
                    "invalid: unsupported reasoning_effort `{level}` for model `{model_id}`; allowed: {}",
                    allowed.join(", ")
                )));
            }
            apply_reasoning_effort_override(&mut resolved.snapshot, Some(level));
        }
        Ok(resolved)
    }

    /// 重启后首次触达线程时按 `active_epoch.model_id` 与持久化配置快照恢复线程级配置。
    pub async fn restore_thread_config_on_first_touch(
        &self,
        thread_id: &ThreadId,
    ) -> Result<(), HostError> {
        {
            let restored = self
                .restored_threads
                .lock()
                .expect("restored_threads lock poisoned");
            if restored.contains(thread_id) {
                return Ok(());
            }
        }
        // ~keep 当前进程已显式设置的线程级配置优先，不能被尚未配置的纪元模型名误清空。
        let effective = self.engine.effective_config(thread_id);
        let default_config = self.engine.default_config();
        if serde_json::to_value(&effective).ok() != serde_json::to_value(&default_config).ok() {
            return Ok(());
        }
        let active_epoch = self.engine.store().get_active_epoch(thread_id).await?;
        let Some(epoch) = active_epoch else {
            self.restored_threads
                .lock()
                .expect("restored_threads lock poisoned")
                .insert(thread_id.clone());
            return Ok(());
        };
        let model_id = epoch.model_id;
        if self.providers_config.models.contains_key(&model_id)
            || self.providers_config.default_model.as_deref() == Some(model_id.as_str())
        {
            let mut resolved = self
                .providers_config
                .resolve_model(&model_id, &self.catalog)
                .map_err(|err| HostError::Assembly(err.to_string()))?;
            // ~keep 从纪元清单锁定的 CAS 快照回放运行时思考强度覆写，保证重启前后档位一致。
            if let Ok(Some(bytes)) = self
                .engine
                .cas()
                .get_bytes(&epoch.manifest.harness_config_hash)
                .await
                && let Ok(persisted) = serde_json::from_slice::<HarnessConfigSnapshot>(&bytes)
                && let Some(effort) = configured_reasoning_effort(&persisted)
            {
                let allowed = self
                    .providers_config
                    .resolve_model_reasoning_levels(&model_id, &self.catalog);
                if allowed.iter().any(|candidate| candidate == &effort) {
                    apply_reasoning_effort_override(&mut resolved.snapshot, Some(&effort));
                }
            }
            self.engine.set_thread_config(thread_id, resolved.snapshot);
        } else {
            tracing::warn!(
                thread_id = %thread_id,
                model_id = %model_id,
                "active epoch model is no longer configured; falling back to default config"
            );
            self.engine.clear_thread_config(thread_id);
        }
        // ~keep 恢复失败时不得提前标记，确保下次触达可重试。
        self.restored_threads
            .lock()
            .expect("restored_threads lock poisoned")
            .insert(thread_id.clone());
        Ok(())
    }

    /// 访问可选的 MCP 状态与 Turn 边界上下文增量桥。
    pub fn mcp_bridge(&self) -> Option<&Arc<dyn McpHostBridge>> {
        self.mcp_bridge.as_ref()
    }

    /// 访问统一插件挂载管理器。
    pub fn plugin_mount(&self) -> &Arc<PluginMountManager> {
        &self.plugin_mount
    }

    /// 访问环境传感器运行器。
    pub fn sensors(&self) -> &Arc<ContextSensorRunner> {
        &self.sensors
    }

    /// 访问宿主原语集合（已接入文件漂移登记回调）。
    pub fn host_primitives(&self) -> &Arc<HostPrimitives> {
        &self.host_primitives
    }

    /// 访问 JS 工具注册表。
    pub fn js_tools(&self) -> &Arc<JsToolRegistry> {
        &self.js_tools
    }

    /// 重扫项目本地 JS 工具覆写并重新注册进插件挂载管理器。
    pub fn reload_js_tools(&self, project_root: &Path) -> Result<(), HostError> {
        self.js_tools
            .reload_local(Some(project_root))
            .map_err(|err| HostError::Assembly(format!("reload js tools: {err}")))?;
        let _ = self.js_tools.register_into_plugin_mount(
            &self.plugin_mount,
            Arc::clone(&self.host_primitives),
            Some(Arc::clone(&self.engine)),
        )?;
        // ~keep 重放预注册 boot 工具，确保 reload_js_tools 不会反转其同名 wire_name 优先级。
        for (mount, tool) in &self.boot_mounts {
            self.plugin_mount
                .register_tool(mount.clone(), Arc::clone(tool))?;
        }
        Ok(())
    }

    /// 访问宿主统一注入时钟。
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// 访问邀请令牌仓库。
    pub fn invites(&self) -> &Arc<InviteStore> {
        &self.invites
    }

    /// 访问 HTML Overlay 单次帧票证仓库。
    pub fn frame_tickets(&self) -> &Arc<FrameTicketStore> {
        &self.frame_tickets
    }

    /// 访问跨连接共享的在线状态注册表。
    pub fn presence(&self) -> &Arc<PresenceRegistry> {
        &self.presence
    }

    /// 注册一个环境传感器及其目录描述符，供后续 TurnPrepare 自动拉取。
    pub fn register_sensor(
        &self,
        descriptor: PluginMountDescriptor,
        sensor: Arc<dyn ContextSensor>,
    ) -> Result<(), HostError> {
        self.plugin_mount.register_sensor(descriptor)?;
        self.sensors.register_sensor(sensor);
        Ok(())
    }

    /// 注册一个带版本的工具到插件池并同步注册进全局工具表。
    pub fn register_tool(
        &self,
        descriptor: PluginMountDescriptor,
        tool: Arc<dyn Tool>,
    ) -> Result<(), HostError> {
        self.plugin_mount
            .register_tool(descriptor, Arc::clone(&tool))?;
        self.engine.register_tool(tool);
        Ok(())
    }

    /// 为指定 `[[Thread]]` 绑定独立配置快照（未设时回退全局默认配置）。
    pub fn set_thread_config(&self, thread_id: &ThreadId, config: HarnessConfigSnapshot) {
        self.engine.set_thread_config(thread_id, config);
    }

    /// 应用人类管理面插件指令（可操作 Global/Project/Thread/Ephemeral 叠层）。
    pub fn apply_plugin_directive(&self, directive: MountDirective) -> Result<(), HostError> {
        self.plugin_mount.apply_directive(directive)
    }

    /// 构造绑定当前运行时的 Profile 工具解析器。
    pub fn plugin_tool_resolver(&self) -> PluginToolResolver {
        PluginToolResolver::new(Arc::clone(&self.plugin_mount))
    }

    /// 访问微内核实例。
    pub fn engine(&self) -> &Arc<CoreEngine> {
        &self.engine
    }

    /// 访问底层存储底座实例。
    pub fn storage(&self) -> &Arc<SqliteStorage> {
        &self.storage
    }

    /// 访问 FTS5 增量投影器。
    pub fn fts_projector(&self) -> &Arc<FtsCatchUpProjector> {
        &self.fts_projector
    }

    /// 访问同仓串行写保护与 Opt-in Worktree 协调器。
    pub fn write_coordinator(&self) -> &ProjectWriteCoordinator {
        &self.write_coordinator
    }

    /// 返回启动期崩溃恢复统计报告。
    pub fn boot_report(&self) -> &BootReconcileReport {
        &self.boot_report
    }

    /// 优雅停止并按依赖逆序释放 `rutis` 纤维树。
    pub async fn shutdown(&self) -> Result<(), HostError> {
        let ctx = self
            .root_ctx
            .lock()
            .expect("root_ctx mutex poisoned")
            .take();
        if let Some(ctx) = ctx {
            ctx.shutdown()
                .await
                .map_err(|e| HostError::Assembly(format!("rutis shutdown failed: {e}")))?;
        }
        Ok(())
    }
}

fn default_home_tools_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".xylitol").join("tools"))
}

fn telemetry_extension_flag(config: &HarnessConfigSnapshot, key: &str) -> Option<bool> {
    config
        .extensions
        .get("telemetry")
        .and_then(|telemetry| telemetry.get(key))
        .and_then(serde_json::Value::as_bool)
}

fn static_run_code_tools(engine: &CoreEngine, js_tools: &JsToolRegistry) -> Vec<ToolDescriptor> {
    let mut by_wire: BTreeMap<String, ToolDescriptor> = BTreeMap::new();
    for descriptor in engine.build_tool_manifest().tools {
        by_wire
            .entry(descriptor.wire_name.clone())
            .or_insert(descriptor);
    }
    for descriptor in js_tools.descriptors() {
        by_wire
            .entry(descriptor.wire_name.clone())
            .or_insert(descriptor);
    }
    by_wire.into_values().collect()
}
