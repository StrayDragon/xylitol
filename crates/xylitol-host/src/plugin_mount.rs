//! 插件挂载元信息、4 层叠层求值、Profile 工具解析与 `plugin_list` / `plugin_mount` 宿主元工具。

use crate::assembly::HostError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use xylitol_core::{Clock, CoreEngine, EventBus};
use xylitol_providers::{
    ProfileToolsConfig, ToolCopyOverride, canonical_json_bytes, compute_tool_schema_digest,
    configured_profile_tools,
};
use xylitol_sdk::*;

/// 插件控制面：人类专属或允许 Agent 通过 `plugin_mount` 切换。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlPlane {
    HumanOnly,
    AgentTogglable,
}

/// 插件挂载作用域（4 层叠层优先级：Global < Project < Thread < Ephemeral）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum MountScope {
    Global,
    Project { project_root: PathBuf },
    Thread { thread_id: ThreadId },
    Ephemeral { thread_id: ThreadId, ttl_turns: u32 },
}

/// 插件能力类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCapabilityKind {
    Sensor,
    Tool,
}

/// 插件挂载目录条目（多版本注册）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginMountDescriptor {
    pub plugin_id: String,
    pub version: String,
    pub kind: PluginCapabilityKind,
    pub control_plane: ControlPlane,
    pub default_enabled: bool,
    pub description: String,
}

/// 挂载/切换指令。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountDirective {
    pub plugin_id: String,
    pub version_req: Option<String>,
    pub enabled: bool,
    pub scope: MountScope,
}

/// `rutis` 运行时纤维状态的自有只读投影（绝不暴露 `rutis` 类型）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiberSummary {
    pub name: String,
    pub state: String,
}

/// 单插件的叠层生效态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectivePluginState {
    pub plugin_id: String,
    pub version: String,
    pub kind: PluginCapabilityKind,
    pub control_plane: ControlPlane,
    pub enabled: bool,
    pub versions: Vec<String>,
}

/// `plugin_list` 元工具返回的联合快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginListSnapshot {
    pub fibers: Vec<FiberSummary>,
    pub catalog: Vec<PluginMountDescriptor>,
    pub effective: Vec<EffectivePluginState>,
}

/// 纤维摘要回调类型（闭包内部可持有 `rutis` 上下文，但公共签名只出现自有 DTO）。
pub type DiagnosticsProvider = Arc<dyn Fn() -> Vec<FiberSummary> + Send + Sync>;

#[derive(Clone)]
struct RegisteredTool {
    descriptor: PluginMountDescriptor,
    tool: Arc<dyn Tool>,
}

/// 按线程非 `run_code` 工具描述符派生线程级 `run_code` 的工厂。
pub type RunCodeFactory = Arc<dyn Fn(Vec<ToolDescriptor>) -> Arc<dyn Tool> + Send + Sync>;

#[derive(Clone)]
struct CachedRunCode {
    descriptors_hash: String,
    tool: Arc<dyn Tool>,
}

#[derive(Debug, Clone)]
struct ActiveDirective {
    directive: MountDirective,
    ttl_remaining: Option<u32>,
}

struct AuditSink {
    store: Arc<dyn FactStore>,
    bus: EventBus,
    clock: Arc<dyn Clock>,
}

#[derive(Debug, Clone)]
struct EffectivePlugin {
    descriptor: PluginMountDescriptor,
    enabled: bool,
    versions: Vec<String>,
}

/// 管理多版本插件目录、4 层叠层指令与线程工具解析。
pub struct PluginMountManager {
    sensors: RwLock<Vec<PluginMountDescriptor>>,
    tools: RwLock<Vec<RegisteredTool>>,
    directives: RwLock<Vec<ActiveDirective>>,
    pending: RwLock<HashMap<ThreadId, Vec<MountDirective>>>,
    diagnostics: RwLock<Option<DiagnosticsProvider>>,
    audit: RwLock<Option<AuditSink>>,
    run_code_factory: RwLock<Option<RunCodeFactory>>,
    run_code_cache: RwLock<HashMap<ThreadId, CachedRunCode>>,
}

impl Default for PluginMountManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginMountManager {
    /// 构造空插件挂载管理器。
    pub fn new() -> Self {
        Self {
            sensors: RwLock::new(Vec::new()),
            tools: RwLock::new(Vec::new()),
            directives: RwLock::new(Vec::new()),
            pending: RwLock::new(HashMap::new()),
            diagnostics: RwLock::new(None),
            audit: RwLock::new(None),
            run_code_factory: RwLock::new(None),
            run_code_cache: RwLock::new(HashMap::new()),
        }
    }

    /// 注入线程级 `run_code` 工厂（由组合根在启动期装配）。
    pub fn set_run_code_factory(&self, factory: RunCodeFactory) {
        *self
            .run_code_factory
            .write()
            .expect("plugin run_code_factory lock poisoned") = Some(factory);
    }

    /// 注册传感器目录条目（同 plugin_id/version 覆盖）。
    pub fn register_sensor(&self, descriptor: PluginMountDescriptor) -> Result<(), HostError> {
        if descriptor.kind != PluginCapabilityKind::Sensor {
            return Err(HostError::PluginMount(format!(
                "descriptor for `{}` must have Sensor kind",
                descriptor.plugin_id
            )));
        }
        if descriptor.plugin_id.is_empty() || descriptor.version.is_empty() {
            return Err(HostError::PluginMount(
                "plugin descriptor requires non-empty plugin_id and version".into(),
            ));
        }
        let mut sensors = self.sensors.write().expect("plugin sensors lock poisoned");
        sensors.retain(|existing| {
            !(existing.plugin_id == descriptor.plugin_id && existing.version == descriptor.version)
        });
        sensors.push(descriptor);
        Ok(())
    }

    /// 注册工具实例及其目录条目（支持同一 plugin_id 多版本共存）。
    pub fn register_tool(
        &self,
        descriptor: PluginMountDescriptor,
        tool: Arc<dyn Tool>,
    ) -> Result<(), HostError> {
        if descriptor.kind != PluginCapabilityKind::Tool {
            return Err(HostError::PluginMount(format!(
                "descriptor for `{}` must have Tool kind",
                descriptor.plugin_id
            )));
        }
        if descriptor.plugin_id.is_empty() || descriptor.version.is_empty() {
            return Err(HostError::PluginMount(
                "plugin descriptor requires non-empty plugin_id and version".into(),
            ));
        }
        let mut tools = self.tools.write().expect("plugin tools lock poisoned");
        tools.retain(|existing| {
            !(existing.descriptor.plugin_id == descriptor.plugin_id
                && existing.descriptor.version == descriptor.version
                && existing.tool.descriptor().wire_name == tool.descriptor().wire_name)
        });
        tools.push(RegisteredTool { descriptor, tool });
        Ok(())
    }

    /// 设置 `rutis` 诊断读数回调（由组合根注入，避免内部类型外泄）。
    pub fn set_diagnostics_provider(&self, provider: DiagnosticsProvider) {
        *self
            .diagnostics
            .write()
            .expect("plugin diagnostics lock poisoned") = Some(provider);
    }

    /// 设置审计事实落盘依赖（`FactStore`、`EventBus` 与同一注入时钟）。
    pub fn set_audit_sink(&self, store: Arc<dyn FactStore>, bus: EventBus, clock: Arc<dyn Clock>) {
        *self.audit.write().expect("plugin audit lock poisoned") =
            Some(AuditSink { store, bus, clock });
    }

    /// 返回纤维摘要快照。
    pub fn fibers(&self) -> Vec<FiberSummary> {
        let provider = self
            .diagnostics
            .read()
            .expect("plugin diagnostics lock poisoned")
            .clone();
        provider.map(|provider| provider()).unwrap_or_default()
    }

    /// 返回传感器与工具目录的全量去重列表。
    pub fn catalog(&self) -> Vec<PluginMountDescriptor> {
        let mut catalog = self
            .sensors
            .read()
            .expect("plugin sensors lock poisoned")
            .clone();
        catalog.extend(
            self.tools
                .read()
                .expect("plugin tools lock poisoned")
                .iter()
                .map(|registered| registered.descriptor.clone()),
        );
        catalog.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| a.plugin_id.cmp(&b.plugin_id))
                .then_with(|| version_cmp(&a.version, &b.version))
        });
        catalog
    }

    /// 判断指定插件类别与标识是否已注册。
    pub fn has_plugin(&self, plugin_id: &str, kind: PluginCapabilityKind) -> bool {
        match kind {
            PluginCapabilityKind::Sensor => self
                .sensors
                .read()
                .expect("plugin sensors lock poisoned")
                .iter()
                .any(|descriptor| descriptor.plugin_id == plugin_id),
            PluginCapabilityKind::Tool => self
                .tools
                .read()
                .expect("plugin tools lock poisoned")
                .iter()
                .any(|registered| registered.descriptor.plugin_id == plugin_id),
        }
    }

    /// 判断指定 `(plugin_id, version, wire_name)` 工具条目是否已预注册。
    pub fn has_tool_entry(&self, plugin_id: &str, version: &str, wire_name: &str) -> bool {
        self.tools
            .read()
            .expect("plugin tools lock poisoned")
            .iter()
            .any(|registered| {
                registered.descriptor.plugin_id == plugin_id
                    && registered.descriptor.version == version
                    && registered.tool.descriptor().wire_name == wire_name
            })
    }

    /// 人类/受控管理面直接应用一条指令（可操作 Global/Project/Thread/Ephemeral）。
    pub fn apply_directive(&self, directive: MountDirective) -> Result<(), HostError> {
        self.validate_directive(&directive)?;
        let ttl_remaining = match &directive.scope {
            MountScope::Ephemeral { ttl_turns, .. } => Some(*ttl_turns),
            _ => None,
        };
        let mut directives = self
            .directives
            .write()
            .expect("plugin directives lock poisoned");
        directives.retain(|active| {
            !(active.directive.plugin_id == directive.plugin_id
                && active.directive.scope == directive.scope)
        });
        directives.push(ActiveDirective {
            directive,
            ttl_remaining,
        });
        Ok(())
    }

    /// Agent 侧受控调度：仅允许当前线程的 Thread/Ephemeral 与 AgentTogglable 插件，且只排队不立即生效。
    pub fn schedule_agent_directive(
        &self,
        thread_id: &ThreadId,
        directive: MountDirective,
    ) -> Result<(), HostError> {
        match &directive.scope {
            MountScope::Thread { thread_id: target } => {
                if target != thread_id {
                    return Err(HostError::PluginMount(
                        "agent plugin_mount directive thread does not match current thread".into(),
                    ));
                }
            }
            MountScope::Ephemeral {
                thread_id: target,
                ttl_turns,
            } => {
                if target != thread_id {
                    return Err(HostError::PluginMount(
                        "agent plugin_mount directive thread does not match current thread".into(),
                    ));
                }
                if *ttl_turns == 0 {
                    return Err(HostError::PluginMount(
                        "ephemeral plugin_mount requires ttl_turns > 0".into(),
                    ));
                }
            }
            MountScope::Global | MountScope::Project { .. } => {
                return Err(HostError::PluginMount(
                    "agent plugin_mount only allows thread or ephemeral scope".into(),
                ));
            }
        }
        let descriptors = self.resolve_target_descriptors(&directive)?;
        if descriptors
            .iter()
            .any(|descriptor| descriptor.control_plane != ControlPlane::AgentTogglable)
        {
            return Err(HostError::PluginMount(format!(
                "plugin `{}` is HumanOnly and cannot be toggled by an agent",
                directive.plugin_id
            )));
        }
        self.validate_version_req(&directive)?;
        self.pending
            .write()
            .expect("plugin pending lock poisoned")
            .entry(thread_id.clone())
            .or_default()
            .push(directive);
        Ok(())
    }

    /// 查看指定线程待应用指令数量。
    pub fn pending_directive_count(&self, thread_id: &ThreadId) -> usize {
        self.pending
            .read()
            .expect("plugin pending lock poisoned")
            .get(thread_id)
            .map(Vec::len)
            .unwrap_or(0)
    }

    /// TurnPrepare 边界：扣减 Ephemeral TTL、应用排队指令，并在工具清单变化时更新线程工具集。
    pub async fn sync_turn_boundary(
        &self,
        thread: &ThreadProjection,
        effective_config: &HarnessConfigSnapshot,
        engine: &CoreEngine,
    ) -> Result<(), HostError> {
        let mut expired = Vec::new();
        {
            let mut directives = self
                .directives
                .write()
                .expect("plugin directives lock poisoned");
            directives.retain_mut(|active| {
                if let MountScope::Ephemeral {
                    thread_id,
                    ttl_turns,
                } = &active.directive.scope
                    && thread_id == &thread.thread_id
                {
                    if let Some(ttl) = &mut active.ttl_remaining {
                        if *ttl <= 1 {
                            expired.push(active.directive.clone());
                            return false;
                        }
                        *ttl -= 1;
                    } else if *ttl_turns == 0 {
                        expired.push(active.directive.clone());
                        return false;
                    }
                }
                true
            });
        }
        for directive in expired {
            let data = serde_json::json!({
                "plugin_id": directive.plugin_id,
                "version_req": directive.version_req,
                "enabled": directive.enabled,
                "scope": directive.scope,
                "thread_id": thread.thread_id,
            });
            self.commit_audit_with_engine(engine, &thread.thread_id, "expired", data)
                .await?;
        }

        let pending = self
            .pending
            .write()
            .expect("plugin pending lock poisoned")
            .remove(&thread.thread_id)
            .unwrap_or_default();
        if !pending.is_empty() {
            let mut directives = self
                .directives
                .write()
                .expect("plugin directives lock poisoned");
            for directive in pending {
                let ttl_remaining = match &directive.scope {
                    MountScope::Ephemeral { ttl_turns, .. } => Some(*ttl_turns),
                    _ => None,
                };
                directives.retain(|active| {
                    !(active.directive.plugin_id == directive.plugin_id
                        && active.directive.scope == directive.scope)
                });
                directives.push(ActiveDirective {
                    directive,
                    ttl_remaining,
                });
            }
        }

        let profile_tools = configured_profile_tools(effective_config)
            .map_err(|err| HostError::PluginMount(err.to_string()))?;
        let resolved = self.resolve_tools_with_config(
            &thread.thread_id,
            thread.effective_local_dir(),
            &profile_tools,
        )?;
        let resolved = self.apply_run_code_derivation(&thread.thread_id, resolved);
        let mut descriptors: Vec<ToolDescriptor> = resolved
            .iter()
            .map(|tool| tool.descriptor().clone())
            .collect();
        descriptors.sort_by(|a, b| a.wire_name.cmp(&b.wire_name));
        let resolved_manifest = ToolManifestSnapshot::canonical(1, descriptors);
        let current_manifest = engine.build_tool_manifest_for(&thread.thread_id);
        if current_manifest.tools != resolved_manifest.tools {
            engine.set_thread_tools(&thread.thread_id, resolved);
        }
        Ok(())
    }

    /// 纯读预览指定线程在给定 Profile 工具配置下的最终工具清单（含线程级 `run_code` `.d.ts`）。
    pub fn preview_thread_manifest(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        profile_tools: &ProfileToolsConfig,
    ) -> Result<ToolManifestSnapshot, HostError> {
        let resolved = self.resolve_tools_with_config(thread_id, project_root, profile_tools)?;
        let resolved = self.apply_run_code_derivation(thread_id, resolved);
        let mut descriptors: Vec<ToolDescriptor> = resolved
            .iter()
            .map(|tool| tool.descriptor().clone())
            .collect();
        descriptors.sort_by(|a, b| a.wire_name.cmp(&b.wire_name));
        Ok(ToolManifestSnapshot::canonical(1, descriptors))
    }

    fn apply_run_code_derivation(
        &self,
        thread_id: &ThreadId,
        tools: Vec<Arc<dyn Tool>>,
    ) -> Vec<Arc<dyn Tool>> {
        let factory = self
            .run_code_factory
            .read()
            .expect("plugin run_code_factory lock poisoned")
            .clone();
        let Some(factory) = factory else {
            return tools;
        };
        let has_run_code = tools
            .iter()
            .any(|tool| tool.descriptor().wire_name == "run_code");
        if !has_run_code {
            return tools;
        }
        let mut non_run_code: Vec<ToolDescriptor> = tools
            .iter()
            .filter(|tool| tool.descriptor().wire_name != "run_code")
            .map(|tool| tool.descriptor().clone())
            .collect();
        non_run_code.sort_by(|a, b| a.wire_name.cmp(&b.wire_name));
        let descriptors_hash = blake3::hash(&canonical_json_bytes(&non_run_code))
            .to_hex()
            .to_string();
        let cached = {
            let cache = self
                .run_code_cache
                .read()
                .expect("plugin run_code_cache lock poisoned");
            cache.get(thread_id).cloned()
        };
        let derived = match cached {
            Some(cached) if cached.descriptors_hash == descriptors_hash => cached.tool,
            _ => {
                let tool = factory(non_run_code);
                self.run_code_cache
                    .write()
                    .expect("plugin run_code_cache lock poisoned")
                    .insert(
                        thread_id.clone(),
                        CachedRunCode {
                            descriptors_hash,
                            tool: Arc::clone(&tool),
                        },
                    );
                tool
            }
        };
        tools
            .into_iter()
            .map(|tool| {
                if tool.descriptor().wire_name == "run_code" {
                    Arc::clone(&derived)
                } else {
                    tool
                }
            })
            .collect()
    }

    /// 解析指定线程在当前叠层与 Profile 工具选装下的最终工具集。
    pub fn resolve_tools_for(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        profile_tools: &ProfileToolsConfig,
    ) -> Result<Vec<Arc<dyn Tool>>, HostError> {
        self.resolve_tools_with_config(thread_id, project_root, profile_tools)
    }

    /// 判断插件是否在当前线程叠层下启用。
    pub fn is_plugin_enabled(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        plugin_id: &str,
        kind: PluginCapabilityKind,
    ) -> bool {
        self.effective_plugins(thread_id, project_root, kind)
            .into_iter()
            .find(|plugin| plugin.descriptor.plugin_id == plugin_id)
            .map(|plugin| plugin.enabled)
            .unwrap_or(false)
    }

    /// 返回类别的全部插件叠层生效态。
    pub fn effective_states(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
    ) -> Vec<EffectivePluginState> {
        let mut states = Vec::new();
        for kind in [PluginCapabilityKind::Sensor, PluginCapabilityKind::Tool] {
            for plugin in self.effective_plugins(thread_id, project_root, kind) {
                states.push(EffectivePluginState {
                    plugin_id: plugin.descriptor.plugin_id,
                    version: plugin.descriptor.version,
                    kind,
                    control_plane: plugin.descriptor.control_plane,
                    enabled: plugin.enabled,
                    versions: plugin.versions,
                });
            }
        }
        states
    }

    /// 联合快照（纤维 + 目录 + 叠层生效态），供 `plugin_list` 直接输出。
    pub fn list_snapshot(&self, thread_id: &ThreadId, project_root: &Path) -> PluginListSnapshot {
        PluginListSnapshot {
            fibers: self.fibers(),
            catalog: self.catalog(),
            effective: self.effective_states(thread_id, project_root),
        }
    }

    /// 写入一条 `plugin.mount` 审计扩展事实并广播（若未配置审计依赖则跳过）。
    pub async fn write_audit_fact(
        &self,
        thread_id: &ThreadId,
        ext_type: &str,
        data: serde_json::Value,
    ) -> Result<(), HostError> {
        let sink = {
            let guard = self.audit.read().expect("plugin audit lock poisoned");
            guard.as_ref().map(|sink| {
                (
                    Arc::clone(&sink.store),
                    sink.bus.clone(),
                    Arc::clone(&sink.clock),
                )
            })
        };
        let Some((store, bus, clock)) = sink else {
            return Ok(());
        };
        let latest = store
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| HostError::PluginMount(format!("thread {thread_id} not found")))?;
        let command = AppendFactCommand {
            thread_id: thread_id.clone(),
            expected_thread_seq: latest.head_thread_seq,
            fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
            schema_version: CURRENT_FACT_SCHEMA_VERSION,
            causation_id: None,
            correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
            idempotency_key: None,
            created_at_ms: clock.now_ms(),
            payload: Fact::ExtensionFact {
                namespace: "plugin.mount".into(),
                ext_type: ext_type.into(),
                critical: false,
                cas_refs: vec![],
                data,
            },
        };
        let receipt = store.append(command).await?;
        if !receipt.was_duplicate {
            bus.publish_fact(receipt.envelope);
        }
        Ok(())
    }

    async fn commit_audit_with_engine(
        &self,
        engine: &CoreEngine,
        thread_id: &ThreadId,
        ext_type: &str,
        data: serde_json::Value,
    ) -> Result<(), HostError> {
        let latest = engine
            .store()
            .get_thread(thread_id)
            .await?
            .ok_or_else(|| HostError::PluginMount(format!("thread {thread_id} not found")))?;
        engine
            .commit_fact(AppendFactCommand {
                thread_id: thread_id.clone(),
                expected_thread_seq: latest.head_thread_seq,
                fact_id: FactId::from(format!("f_{}", Uuid::now_v7())),
                schema_version: CURRENT_FACT_SCHEMA_VERSION,
                causation_id: None,
                correlation_id: CorrelationId::from(format!("corr_{}", Uuid::now_v7())),
                idempotency_key: None,
                created_at_ms: self.audit_now_ms(),
                payload: Fact::ExtensionFact {
                    namespace: "plugin.mount".into(),
                    ext_type: ext_type.into(),
                    critical: false,
                    cas_refs: vec![],
                    data,
                },
            })
            .await?;
        Ok(())
    }

    fn audit_now_ms(&self) -> i64 {
        self.audit
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|sink| sink.clock.now_ms()))
            .unwrap_or_else(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_millis() as i64)
                    .unwrap_or(0)
            })
    }

    fn validate_directive(&self, directive: &MountDirective) -> Result<(), HostError> {
        if !self.has_plugin_any_kind(&directive.plugin_id) {
            return Err(HostError::PluginMount(format!(
                "unknown plugin `{}`",
                directive.plugin_id
            )));
        }
        if let MountScope::Ephemeral { ttl_turns, .. } = &directive.scope
            && *ttl_turns == 0
        {
            return Err(HostError::PluginMount(
                "ephemeral directive requires ttl_turns > 0".into(),
            ));
        }
        self.validate_version_req(directive)
    }

    fn validate_version_req(&self, directive: &MountDirective) -> Result<(), HostError> {
        let Some(version_req) = directive.version_req.as_deref() else {
            return Ok(());
        };
        if version_req == "latest" || version_req.is_empty() {
            return Ok(());
        }
        let exists = self.catalog().into_iter().any(|descriptor| {
            descriptor.plugin_id == directive.plugin_id && descriptor.version == version_req
        });
        if exists {
            Ok(())
        } else {
            Err(HostError::PluginMount(format!(
                "plugin `{}` has no registered version `{version_req}`",
                directive.plugin_id
            )))
        }
    }

    fn has_plugin_any_kind(&self, plugin_id: &str) -> bool {
        self.has_plugin(plugin_id, PluginCapabilityKind::Sensor)
            || self.has_plugin(plugin_id, PluginCapabilityKind::Tool)
    }

    fn resolve_target_descriptors(
        &self,
        directive: &MountDirective,
    ) -> Result<Vec<PluginMountDescriptor>, HostError> {
        let mut grouped: BTreeMap<PluginCapabilityKind, Vec<PluginMountDescriptor>> =
            BTreeMap::new();
        for descriptor in self
            .catalog()
            .into_iter()
            .filter(|descriptor| descriptor.plugin_id == directive.plugin_id)
        {
            grouped.entry(descriptor.kind).or_default().push(descriptor);
        }
        if grouped.is_empty() {
            return Err(HostError::PluginMount(format!(
                "unknown plugin `{}`",
                directive.plugin_id
            )));
        }
        let exact_version = directive
            .version_req
            .as_deref()
            .filter(|version| !version.is_empty() && *version != "latest");
        let mut targets = Vec::new();
        for (_, mut descriptors) in grouped {
            descriptors.sort_by(|a, b| version_cmp(&a.version, &b.version));
            if let Some(version) = exact_version {
                if let Some(descriptor) = descriptors
                    .into_iter()
                    .find(|descriptor| descriptor.version == version)
                {
                    targets.push(descriptor);
                }
            } else if let Some(descriptor) = descriptors.pop() {
                targets.push(descriptor);
            }
        }
        if targets.is_empty() {
            return Err(HostError::PluginMount(format!(
                "plugin `{}` has no registered version `{}`",
                directive.plugin_id,
                exact_version.unwrap_or("latest")
            )));
        }
        Ok(targets)
    }

    fn effective_plugins(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        kind: PluginCapabilityKind,
    ) -> Vec<EffectivePlugin> {
        let mut grouped: BTreeMap<String, Vec<PluginMountDescriptor>> = BTreeMap::new();
        for descriptor in self
            .catalog()
            .into_iter()
            .filter(|descriptor| descriptor.kind == kind)
        {
            grouped
                .entry(descriptor.plugin_id.clone())
                .or_default()
                .push(descriptor);
        }
        let directives = self
            .directives
            .read()
            .expect("plugin directives lock poisoned")
            .clone();
        let matching = matching_layers(&directives, thread_id, project_root);
        let mut result = Vec::new();
        for (plugin_id, mut descriptors) in grouped {
            descriptors.sort_by(|a, b| version_cmp(&a.version, &b.version));
            let mut versions = Vec::new();
            for descriptor in &descriptors {
                if !versions.contains(&descriptor.version) {
                    versions.push(descriptor.version.clone());
                }
            }
            let override_directive = matching
                .iter()
                .rev()
                .find(|active| active.directive.plugin_id == plugin_id);
            let selected_version = match override_directive
                .and_then(|active| active.directive.version_req.as_deref())
                .filter(|version| !version.is_empty() && *version != "latest")
            {
                Some(version) => descriptors
                    .iter()
                    .find(|descriptor| descriptor.version == version)
                    .cloned(),
                None => descriptors.last().cloned(),
            };
            let Some(descriptor) = selected_version else {
                continue;
            };
            let enabled = override_directive
                .map(|active| active.directive.enabled)
                .unwrap_or(descriptor.default_enabled);
            result.push(EffectivePlugin {
                descriptor,
                enabled,
                versions,
            });
        }
        result
    }

    fn resolve_tools_with_config(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        profile: &ProfileToolsConfig,
    ) -> Result<Vec<Arc<dyn Tool>>, HostError> {
        let effective = self.effective_plugins(thread_id, project_root, PluginCapabilityKind::Tool);
        let enabled_versions: BTreeMap<String, (String, bool)> = effective
            .into_iter()
            .map(|plugin| {
                (
                    plugin.descriptor.plugin_id,
                    (plugin.descriptor.version, plugin.enabled),
                )
            })
            .collect();
        let registered = self
            .tools
            .read()
            .expect("plugin tools lock poisoned")
            .clone();
        let mut selected: BTreeMap<String, Arc<dyn Tool>> = BTreeMap::new();
        for entry in &registered {
            let Some((selected_version, enabled)) =
                enabled_versions.get(&entry.descriptor.plugin_id)
            else {
                continue;
            };
            if !enabled || &entry.descriptor.version != selected_version {
                continue;
            }
            let wire_name = entry.tool.descriptor().wire_name.clone();
            selected.insert(wire_name, Arc::clone(&entry.tool));
        }

        let directives = self
            .directives
            .read()
            .expect("plugin directives lock poisoned")
            .clone();
        let mut last_directive_enabled: BTreeMap<String, bool> = BTreeMap::new();
        for active in matching_layers(&directives, thread_id, project_root)
            .into_iter()
            .rev()
        {
            last_directive_enabled
                .entry(active.directive.plugin_id.clone())
                .or_insert(active.directive.enabled);
        }
        let explicitly_disabled: BTreeSet<String> = last_directive_enabled
            .into_iter()
            .filter_map(|(plugin_id, enabled)| (!enabled).then_some(plugin_id))
            .collect();

        for (wire_name, spec) in &profile.wire_map {
            let (plugin_id, version_req) = parse_wire_spec(spec);
            if !enabled_versions.contains_key(&plugin_id) {
                return Err(HostError::PluginMount(format!(
                    "wire_map `{wire_name}` references unknown tool plugin `{plugin_id}`"
                )));
            }
            if explicitly_disabled.contains(&plugin_id) {
                selected.remove(wire_name);
                continue;
            }
            let mut candidates: Vec<&RegisteredTool> = registered
                .iter()
                .filter(|entry| {
                    entry.descriptor.plugin_id == plugin_id
                        && version_matches(&entry.descriptor.version, version_req)
                })
                .collect();
            if candidates.is_empty() {
                return Err(HostError::PluginMount(format!(
                    "wire_map `{wire_name}` references unknown tool plugin `{spec}`"
                )));
            }
            candidates.sort_by(|a, b| {
                version_cmp(&b.descriptor.version, &a.descriptor.version).then_with(|| {
                    a.tool
                        .descriptor()
                        .wire_name
                        .cmp(&b.tool.descriptor().wire_name)
                })
            });
            let chosen = candidates
                .iter()
                .find(|entry| entry.tool.descriptor().wire_name == *wire_name)
                .copied()
                .unwrap_or(candidates[0]);
            selected.insert(
                wire_name.clone(),
                alias_tool(Arc::clone(&chosen.tool), wire_name),
            );
        }

        let include: BTreeSet<&str> = profile.include.iter().map(String::as_str).collect();
        let exclude: BTreeSet<&str> = profile.exclude.iter().map(String::as_str).collect();
        let tools = selected
            .into_iter()
            .filter(|(wire_name, _)| {
                (include.is_empty() || include.contains(wire_name.as_str()))
                    && !exclude.contains(wire_name.as_str())
            })
            .map(|(wire_name, tool)| {
                apply_tool_copy_override(&wire_name, tool, profile.overrides.get(&wire_name))
            })
            .collect::<Result<Vec<_>, HostError>>()?;
        Ok(tools)
    }
}

/// 供宿主编译/测试直接调用的工具解析器。
pub struct PluginToolResolver {
    manager: Arc<PluginMountManager>,
}

impl PluginToolResolver {
    /// 以共享插件挂载管理器构造解析器。
    pub fn new(manager: Arc<PluginMountManager>) -> Self {
        Self { manager }
    }

    /// 解析最终生效工具集。
    pub fn resolve_tools(
        &self,
        thread_id: &ThreadId,
        project_root: &Path,
        profile_tools: &ProfileToolsConfig,
    ) -> Result<Vec<Arc<dyn Tool>>, HostError> {
        self.manager
            .resolve_tools_for(thread_id, project_root, profile_tools)
    }
}

/// 标准宿主只读元工具 `plugin_list`。
pub struct PluginListTool {
    descriptor: ToolDescriptor,
    manager: Arc<PluginMountManager>,
}

impl PluginListTool {
    /// 构造 `plugin_list` 元工具。
    pub fn new(manager: Arc<PluginMountManager>) -> Self {
        let description = "List rutis runtime fibers plus registered sensor/tool plugin catalog, versions, and current thread effective mount state.";
        let json_schema = serde_json::json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "xylitol.builtin.plugin_list".into(),
                wire_name: "plugin_list".into(),
                version: "1.0.0".into(),
                schema_digest: compute_tool_schema_digest(description, &json_schema),
                description: description.into(),
                json_schema,
                side_effect: SideEffectClass::ReadOnly,
                idempotent_hint: true,
            },
            manager,
        }
    }

    /// 访问共享插件挂载管理器。
    pub fn manager(&self) -> &Arc<PluginMountManager> {
        &self.manager
    }
}

#[async_trait]
impl Tool for PluginListTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        _arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let snapshot = self
            .manager
            .list_snapshot(&ctx.thread_id, &ctx.effective_project_root);
        let rendered = serde_json::to_string(&snapshot)
            .map_err(|err| ToolError::Execution(format!("serialize plugin_list: {err}")))?;
        let output = if rendered.len() > CAS_INLINE_THRESHOLD_BYTES {
            let cas_ref = ctx
                .cas
                .put_bytes(rendered.as_bytes(), "application/json")
                .await
                .map_err(|err| ToolError::Execution(err.to_string()))?;
            PayloadOrCas::Cas(cas_ref)
        } else {
            PayloadOrCas::try_inline(rendered)
                .map_err(|err| ToolError::Execution(err.to_string()))?
        };
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output,
            exit_code: Some(0),
        })
    }
}

/// 标准宿主受控元工具 `plugin_mount`。
pub struct PluginMountTool {
    descriptor: ToolDescriptor,
    manager: Arc<PluginMountManager>,
}

impl PluginMountTool {
    /// 构造 `plugin_mount` 元工具。
    pub fn new(manager: Arc<PluginMountManager>) -> Self {
        let description = "Schedule enable, disable, or select_version for an AgentTogglable plugin on the current thread or ephemeral scope; takes effect at the next turn boundary.";
        let json_schema = serde_json::json!({
            "type": "object",
            "required": ["plugin_id"],
            "properties": {
                "plugin_id": { "type": "string" },
                "action": { "type": "string", "enum": ["enable", "disable", "select_version"] },
                "version": { "type": "string" },
                "version_req": { "type": "string" },
                "enabled": { "type": "boolean" },
                "scope": {
                    "oneOf": [
                        { "type": "string", "enum": ["thread", "ephemeral"] },
                        {
                            "type": "object",
                            "required": ["scope"],
                            "properties": {
                                "scope": { "type": "string", "enum": ["thread", "ephemeral"] },
                                "ttl_turns": { "type": "integer", "minimum": 1 }
                            }
                        }
                    ]
                },
                "ttl_turns": { "type": "integer", "minimum": 1 }
            }
        });
        Self {
            descriptor: ToolDescriptor {
                plugin_id: "xylitol.builtin.plugin_mount".into(),
                wire_name: "plugin_mount".into(),
                version: "1.0.0".into(),
                schema_digest: compute_tool_schema_digest(description, &json_schema),
                description: description.into(),
                json_schema,
                side_effect: SideEffectClass::ExternalSideEffect,
                idempotent_hint: false,
            },
            manager,
        }
    }

    /// 访问共享插件挂载管理器。
    pub fn manager(&self) -> &Arc<PluginMountManager> {
        &self.manager
    }
}

#[async_trait]
impl Tool for PluginMountTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let directive = parse_mount_arguments(&ctx.thread_id, &arguments)?;
        self.manager
            .schedule_agent_directive(&ctx.thread_id, directive.clone())
            .map_err(|err| ToolError::InvalidArguments(err.to_string()))?;
        let audit_data = serde_json::json!({
            "plugin_id": directive.plugin_id,
            "version_req": directive.version_req,
            "enabled": directive.enabled,
            "scope": directive.scope,
        });
        self.manager
            .write_audit_fact(&ctx.thread_id, "scheduled", audit_data)
            .await
            .map_err(|err| ToolError::Execution(err.to_string()))?;
        let rendered = format!(
            "Scheduled plugin `{}` change (enabled={}) for the next turn boundary.",
            directive.plugin_id, directive.enabled
        );
        Ok(ToolExecOutput::Completed {
            is_error: false,
            output: PayloadOrCas::try_inline(rendered)
                .map_err(|err| ToolError::Execution(err.to_string()))?,
            exit_code: Some(0),
        })
    }
}

fn parse_mount_arguments(
    thread_id: &ThreadId,
    arguments: &serde_json::Value,
) -> Result<MountDirective, ToolError> {
    let Some(object) = arguments.as_object() else {
        return Err(ToolError::InvalidArguments(
            "plugin_mount arguments must be a JSON object".into(),
        ));
    };
    let plugin_id = object
        .get("plugin_id")
        .and_then(|v| v.as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ToolError::InvalidArguments("missing `plugin_id`".into()))?
        .to_owned();
    let action = object.get("action").and_then(|v| v.as_str());
    let version = object
        .get("version")
        .or_else(|| object.get("version_req"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let enabled = match action {
        Some("enable") => true,
        Some("disable") => false,
        Some("select_version") => {
            if version.as_deref().unwrap_or("").is_empty() {
                return Err(ToolError::InvalidArguments(
                    "select_version requires `version`".into(),
                ));
            }
            true
        }
        Some(other) => {
            return Err(ToolError::InvalidArguments(format!(
                "unsupported plugin_mount action `{other}`"
            )));
        }
        None => match object.get("enabled").and_then(|v| v.as_bool()) {
            Some(enabled) => enabled,
            None if version.is_some() => true,
            None => {
                return Err(ToolError::InvalidArguments(
                    "plugin_mount requires `action` or `enabled`".into(),
                ));
            }
        },
    };

    let scope = match object.get("scope") {
        None => MountScope::Thread {
            thread_id: thread_id.clone(),
        },
        Some(serde_json::Value::String(tag)) => {
            parse_scope_tag(thread_id, tag, object.get("ttl_turns"))?
        }
        Some(serde_json::Value::Object(map)) => {
            let tag = map
                .get("scope")
                .or_else(|| map.get("kind"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| {
                    ToolError::InvalidArguments("scope object requires `scope` field".into())
                })?;
            let ttl = map.get("ttl_turns").or_else(|| object.get("ttl_turns"));
            parse_scope_tag(thread_id, tag, ttl)?
        }
        Some(_) => {
            return Err(ToolError::InvalidArguments(
                "`scope` must be a string or object".into(),
            ));
        }
    };

    Ok(MountDirective {
        plugin_id,
        version_req: version,
        enabled,
        scope,
    })
}

fn parse_scope_tag(
    thread_id: &ThreadId,
    tag: &str,
    ttl_value: Option<&serde_json::Value>,
) -> Result<MountScope, ToolError> {
    match tag {
        "thread" => Ok(MountScope::Thread {
            thread_id: thread_id.clone(),
        }),
        "ephemeral" => {
            let ttl = ttl_value
                .and_then(|v| v.as_u64())
                .and_then(|value| u32::try_from(value).ok())
                .filter(|ttl| *ttl > 0)
                .ok_or_else(|| {
                    ToolError::InvalidArguments("ephemeral scope requires `ttl_turns` >= 1".into())
                })?;
            Ok(MountScope::Ephemeral {
                thread_id: thread_id.clone(),
                ttl_turns: ttl,
            })
        }
        "global" | "project" => Err(ToolError::InvalidArguments(
            "agent plugin_mount only allows thread or ephemeral scope".into(),
        )),
        other => Err(ToolError::InvalidArguments(format!(
            "unsupported plugin_mount scope `{other}`"
        ))),
    }
}

fn matching_layers(
    directives: &[ActiveDirective],
    thread_id: &ThreadId,
    project_root: &Path,
) -> Vec<ActiveDirective> {
    let mut matching: Vec<ActiveDirective> = directives
        .iter()
        .filter(|active| match &active.directive.scope {
            MountScope::Global => true,
            MountScope::Project {
                project_root: scope_root,
            } => scope_root == project_root,
            MountScope::Thread {
                thread_id: scope_thread,
            } => scope_thread == thread_id,
            MountScope::Ephemeral {
                thread_id: scope_thread,
                ttl_turns,
            } => {
                scope_thread == thread_id && *ttl_turns > 0 && active.ttl_remaining.unwrap_or(1) > 0
            }
        })
        .cloned()
        .collect();
    matching.sort_by_key(|active| match &active.directive.scope {
        MountScope::Global => 0,
        MountScope::Project { .. } => 1,
        MountScope::Thread { .. } => 2,
        MountScope::Ephemeral { .. } => 3,
    });
    matching
}

fn parse_wire_spec(spec: &str) -> (String, Option<&str>) {
    match spec.rsplit_once('@') {
        Some((plugin_id, version)) => {
            let version = if version.is_empty() || version == "latest" {
                None
            } else {
                Some(version)
            };
            (plugin_id.to_owned(), version)
        }
        None => (spec.to_owned(), None),
    }
}

fn version_matches(version: &str, requirement: Option<&str>) -> bool {
    requirement.is_none_or(|requirement| requirement == version)
}

fn version_cmp(a: &str, b: &str) -> Ordering {
    let parse = |value: &str| -> Vec<u64> {
        value
            .split(['.', '-'])
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let parts_a = parse(a);
    let parts_b = parse(b);
    parts_a.cmp(&parts_b).then_with(|| a.cmp(b))
}

struct AliasedTool {
    descriptor: ToolDescriptor,
    inner: Arc<dyn Tool>,
}

#[async_trait]
impl Tool for AliasedTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.inner.execute(ctx, arguments).await
    }
}

fn alias_tool(inner: Arc<dyn Tool>, wire_name: &str) -> Arc<dyn Tool> {
    if inner.descriptor().wire_name == wire_name {
        return inner;
    }
    let mut descriptor = inner.descriptor().clone();
    descriptor.wire_name = wire_name.to_owned();
    Arc::new(AliasedTool { descriptor, inner })
}

struct CopyOverrideTool {
    descriptor: ToolDescriptor,
    inner: Arc<dyn Tool>,
}

#[async_trait]
impl Tool for CopyOverrideTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: serde_json::Value,
    ) -> Result<ToolExecOutput, ToolError> {
        self.inner.execute(ctx, arguments).await
    }
}

fn apply_tool_copy_override(
    wire_name: &str,
    tool: Arc<dyn Tool>,
    copy: Option<&ToolCopyOverride>,
) -> Result<Arc<dyn Tool>, HostError> {
    let Some(copy) = copy else {
        return Ok(tool);
    };
    let mut descriptor = tool.descriptor().clone();
    if let Some(description) = &copy.description {
        descriptor.description = description.clone();
    }
    if let Some(append) = &copy.description_append {
        descriptor.description.push_str(append);
    }
    if !copy.param_descriptions.is_empty() {
        let Some(properties) = descriptor
            .json_schema
            .get_mut("properties")
            .and_then(serde_json::Value::as_object_mut)
        else {
            return Err(HostError::PluginMount(format!(
                "tools.overrides `{wire_name}`: tool schema has no `properties` object"
            )));
        };
        for (param, description) in &copy.param_descriptions {
            let Some(property) = properties.get_mut(param) else {
                return Err(HostError::PluginMount(format!(
                    "tools.overrides `{wire_name}`: unknown parameter `{param}` in param_descriptions"
                )));
            };
            let Some(property) = property.as_object_mut() else {
                return Err(HostError::PluginMount(format!(
                    "tools.overrides `{wire_name}`: parameter `{param}` schema must be an object"
                )));
            };
            property.insert(
                "description".into(),
                serde_json::Value::String(description.clone()),
            );
        }
    }
    descriptor.schema_digest =
        compute_tool_schema_digest(&descriptor.description, &descriptor.json_schema);
    Ok(Arc::new(CopyOverrideTool {
        descriptor,
        inner: tool,
    }))
}
