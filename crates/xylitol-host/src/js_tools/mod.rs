//! JS 工具包注册表与 `Tool` 适配器：经 `quickjs-oxide` 沙箱调用宿主原语。

pub mod manifest;

use crate::assembly::HostError;
use crate::js_runtime::{
    BridgeError, BridgeNamespace, SandboxAbort, SandboxBridge, SandboxConfig, run_script,
};
use crate::plugin_mount::{PluginCapabilityKind, PluginMountDescriptor, PluginMountManager};
use crate::primitives::cas::{CasGetRequest, CasPutRequest};
use crate::primitives::exec::ExecArgs;
use crate::primitives::fs::{
    FsGlobRequest, FsListRequest, FsReadRequest, FsSearchRequest, FsStatRequest, FsWriteRequest,
};
use crate::primitives::{HostPrimitives, PrimitiveContext, PrimitiveError};
use async_trait::async_trait;
use manifest::{JsToolError, JsToolPackage, parse_json_argument};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use xylitol_core::CoreEngine;
use xylitol_sdk::{
    AbortReason, CAS_INLINE_THRESHOLD_BYTES, EscalationRequest, GateRequest, GateVerdict,
    PayloadOrCas, SideEffectClass, Tool, ToolDescriptor, ToolError, ToolExecContext,
    ToolExecOutput,
};

const EMBEDDED_PACKAGES: &[(&str, &str, &str)] = &[
    (
        "edit_guided",
        include_str!("builtin/edit_guided/manifest.json"),
        include_str!("builtin/edit_guided/entry.js"),
    ),
    (
        "edit",
        include_str!("builtin/edit/manifest.json"),
        include_str!("builtin/edit/entry.js"),
    ),
    (
        "read",
        include_str!("builtin/read/manifest.json"),
        include_str!("builtin/read/entry.js"),
    ),
    (
        "write",
        include_str!("builtin/write/manifest.json"),
        include_str!("builtin/write/entry.js"),
    ),
    (
        "glob",
        include_str!("builtin/glob/manifest.json"),
        include_str!("builtin/glob/entry.js"),
    ),
    (
        "grep",
        include_str!("builtin/grep/manifest.json"),
        include_str!("builtin/grep/entry.js"),
    ),
    (
        "bash",
        include_str!("builtin/bash/manifest.json"),
        include_str!("builtin/bash/entry.js"),
    ),
];

const HOST_PRIMITIVES: &[&str] = &[
    "exec",
    "fs.read",
    "fs.write",
    "fs.stat",
    "fs.list",
    "fs.glob",
    "fs.search",
    "cas.get",
    "cas.put",
];

const TOOL_RESULT_ENVELOPE_KEY: &str = "__xylitol_tool_result";

/// 已注册 JS 工具条目：挂载描述符与适配器实例。
pub type RegisteredJsTool = (PluginMountDescriptor, Arc<dyn Tool>);

impl JsToolPackage {
    /// 将 JS 工具包投影为 `ToolDescriptor`。
    pub fn to_descriptor(&self) -> ToolDescriptor {
        ToolDescriptor {
            plugin_id: self.manifest.plugin_id.clone(),
            wire_name: self.manifest.wire_name.clone(),
            version: self.manifest.version.clone(),
            schema_digest: self.schema_digest.clone(),
            description: self.manifest.description.clone(),
            json_schema: self.manifest.json_schema.clone(),
            side_effect: self.manifest.side_effect,
            idempotent_hint: self.manifest.idempotent_hint,
        }
    }
}

fn embedded_packages() -> Vec<Arc<JsToolPackage>> {
    EMBEDDED_PACKAGES
        .iter()
        .map(|(name, manifest_raw, entry_js)| {
            let manifest = manifest::JsToolManifest::parse_str(manifest_raw)
                .unwrap_or_else(|err| panic!("embedded js tool `{name}` manifest invalid: {err}"));
            Arc::new(
                JsToolPackage::new(manifest, *entry_js)
                    .unwrap_or_else(|err| {
                        panic!("embedded js tool `{name}` package invalid: {err}")
                    })
                    .with_trusted_ephemeral_read_only(),
            )
        })
        .collect()
}

/// JS 工具包注册表：内嵌默认为底，本地目录按项目 > 用户目录 > 内嵌优先级覆写。
pub struct JsToolRegistry {
    embedded: Vec<Arc<JsToolPackage>>,
    home_tools_dir: Option<PathBuf>,
    home_packages_root: Option<PathBuf>,
    default_project_root: Option<PathBuf>,
    packages: RwLock<Vec<Arc<JsToolPackage>>>,
}

impl Default for JsToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl JsToolRegistry {
    /// 仅加载内嵌默认包（显式本地根由 `reload_local` 引入）。
    pub fn new() -> Self {
        let embedded = embedded_packages();
        let packages = RwLock::new(embedded.clone());
        Self {
            embedded,
            home_tools_dir: None,
            home_packages_root: None,
            default_project_root: None,
            packages,
        }
    }

    /// 附加用户级工具目录（通常为 `~/.xylitol/tools`）。
    pub fn with_home_tools_dir(home_tools_dir: Option<PathBuf>) -> Self {
        Self::with_roots(home_tools_dir, None)
    }

    /// 附加用户级工具目录与默认项目根（无显式项目根时自动扫描其包工具）。
    pub fn with_roots(
        home_tools_dir: Option<PathBuf>,
        default_project_root: Option<PathBuf>,
    ) -> Self {
        let mut registry = Self::new();
        registry.home_packages_root = home_tools_dir
            .as_ref()
            .and_then(|dir| dir.parent())
            .map(|root| root.join("packages"));
        registry.home_tools_dir = home_tools_dir;
        registry.default_project_root = default_project_root;
        registry
    }

    /// 重新扫描用户与项目本地工具目录并重建确定性包池。
    pub fn reload_local(&self, project_root: Option<&Path>) -> Result<(), JsToolError> {
        let project_root = project_root.or(self.default_project_root.as_deref());
        let mut local: BTreeMap<(String, String), Arc<JsToolPackage>> = BTreeMap::new();
        if let Some(home_packages) = &self.home_packages_root {
            scan_package_tools_roots(home_packages, &mut local)?;
        }
        if let Some(home) = &self.home_tools_dir
            && home.exists()
        {
            scan_tools_root(home, &mut local)?;
        }
        if let Some(project_root) = project_root {
            let project_packages = project_root.join(".xylitol").join("packages");
            scan_package_tools_roots(&project_packages, &mut local)?;
            let project_tools = project_root.join(".xylitol").join("tools");
            if project_tools.exists() {
                scan_tools_root(&project_tools, &mut local)?;
            }
        }
        let mut merged: BTreeMap<(String, String), Arc<JsToolPackage>> = BTreeMap::new();
        for package in &self.embedded {
            merged.insert(
                (
                    package.manifest.plugin_id.clone(),
                    package.manifest.version.clone(),
                ),
                Arc::clone(package),
            );
        }
        for (key, package) in local {
            merged.insert(key, package);
        }
        let mut packages: Vec<Arc<JsToolPackage>> = merged.into_values().collect();
        packages.sort_by(|a, b| {
            a.manifest
                .plugin_id
                .cmp(&b.manifest.plugin_id)
                .then_with(|| a.manifest.version.cmp(&b.manifest.version))
        });
        *self
            .packages
            .write()
            .expect("js tool packages lock poisoned") = packages;
        Ok(())
    }

    /// 返回当前包池（按 `plugin_id` / `version` 字典序确定）。
    pub fn packages(&self) -> Vec<Arc<JsToolPackage>> {
        self.packages
            .read()
            .expect("js tool packages lock poisoned")
            .clone()
    }

    /// 返回每个 `wire_name` 的代表性描述符，供静态 `.d.ts` 投影使用（优先 `default` 变体）。
    pub fn descriptors(&self) -> Vec<ToolDescriptor> {
        let mut by_wire: BTreeMap<String, (bool, ToolDescriptor)> = BTreeMap::new();
        for package in self.packages() {
            let is_default = package.manifest.variant == "default";
            let descriptor = package.to_descriptor();
            let replace = match by_wire.get(&descriptor.wire_name) {
                None => true,
                Some((existing_default, existing)) => {
                    (is_default && !*existing_default)
                        || (is_default == *existing_default
                            && (descriptor.plugin_id < existing.plugin_id
                                || (descriptor.plugin_id == existing.plugin_id
                                    && descriptor.version > existing.version)))
                }
            };
            if replace {
                by_wire.insert(descriptor.wire_name.clone(), (is_default, descriptor));
            }
        }
        by_wire
            .into_values()
            .map(|(_, descriptor)| descriptor)
            .collect()
    }

    /// 将全部 JS 工具包注册进 `PluginMountManager`（同 `plugin_id@version` 覆盖）。
    pub fn register_into_plugin_mount(
        &self,
        mount_mgr: &PluginMountManager,
        primitives: Arc<HostPrimitives>,
        engine: Option<Arc<CoreEngine>>,
    ) -> Result<Vec<RegisteredJsTool>, HostError> {
        let mut packages = self.packages();
        packages.sort_by(|a, b| {
            a.manifest
                .wire_name
                .cmp(&b.manifest.wire_name)
                .then_with(|| {
                    (a.manifest.variant != "default").cmp(&(b.manifest.variant != "default"))
                })
                .then_with(|| a.manifest.plugin_id.cmp(&b.manifest.plugin_id))
                .then_with(|| a.manifest.version.cmp(&b.manifest.version))
        });
        let mut registered = Vec::new();
        for package in packages {
            let adapter: Arc<dyn Tool> = Arc::new(JsToolAdapter::new(
                Arc::clone(&package),
                Arc::clone(&primitives),
                engine.clone(),
            ));
            let descriptor = adapter.descriptor().clone();
            let mount = PluginMountDescriptor {
                plugin_id: descriptor.plugin_id.clone(),
                version: descriptor.version.clone(),
                kind: PluginCapabilityKind::Tool,
                control_plane: package.manifest.control_plane,
                default_enabled: package.manifest.variant == "default",
                description: descriptor.description.clone(),
            };
            mount_mgr.register_tool(mount.clone(), Arc::clone(&adapter))?;
            registered.push((mount, adapter));
        }
        Ok(registered)
    }
}

fn scan_package_tools_roots(
    packages_root: &Path,
    out: &mut BTreeMap<(String, String), Arc<JsToolPackage>>,
) -> Result<(), JsToolError> {
    if !packages_root.is_dir() {
        return Ok(());
    }
    let entries = fs::read_dir(packages_root)
        .map_err(|err| JsToolError::Io(format!("read `{}`: {err}", packages_root.display())))?;
    let mut package_dirs = Vec::new();
    for entry in entries {
        let entry = entry
            .map_err(|err| JsToolError::Io(format!("read `{}`: {err}", packages_root.display())))?;
        let path = entry.path();
        if path.is_dir() {
            package_dirs.push(path);
        }
    }
    package_dirs.sort();
    for package_dir in package_dirs {
        let tools_dir = package_dir.join("tools");
        if tools_dir.is_dir() {
            scan_tools_root(&tools_dir, out)?;
        }
    }
    Ok(())
}

fn scan_tools_root(
    root: &Path,
    out: &mut BTreeMap<(String, String), Arc<JsToolPackage>>,
) -> Result<(), JsToolError> {
    let plugin_entries = fs::read_dir(root)
        .map_err(|err| JsToolError::Io(format!("read `{}`: {err}", root.display())))?;
    for plugin_entry in plugin_entries {
        let plugin_entry = plugin_entry
            .map_err(|err| JsToolError::Io(format!("read `{}`: {err}", root.display())))?;
        if !plugin_entry.path().is_dir() {
            continue;
        }
        let plugin_name = plugin_entry.file_name().to_string_lossy().into_owned();
        let version_entries = fs::read_dir(plugin_entry.path()).map_err(|err| {
            JsToolError::Io(format!("read `{}`: {err}", plugin_entry.path().display()))
        })?;
        for version_entry in version_entries {
            let version_entry = version_entry.map_err(|err| {
                JsToolError::Io(format!("read `{}`: {err}", plugin_entry.path().display()))
            })?;
            if !version_entry.path().is_dir() {
                continue;
            }
            let version_name = version_entry.file_name().to_string_lossy().into_owned();
            let package_dir = version_entry.path();
            let manifest_path = package_dir.join("manifest.json");
            let entry_path = package_dir.join("entry.js");
            if !manifest_path.is_file() && !entry_path.is_file() {
                continue;
            }
            if !manifest_path.is_file() || !entry_path.is_file() {
                return Err(JsToolError::InvalidManifest(format!(
                    "package `{}` must contain both manifest.json and entry.js",
                    package_dir.display()
                )));
            }
            let manifest_raw = fs::read_to_string(&manifest_path).map_err(|err| {
                JsToolError::Io(format!("read `{}`: {err}", manifest_path.display()))
            })?;
            let manifest = manifest::JsToolManifest::parse_str(&manifest_raw)?;
            if manifest.plugin_id != plugin_name || manifest.version != version_name {
                return Err(JsToolError::InvalidManifest(format!(
                    "directory `{plugin_name}/{version_name}` does not match manifest {}@{}",
                    manifest.plugin_id, manifest.version
                )));
            }
            let entry_js = fs::read_to_string(&entry_path).map_err(|err| {
                JsToolError::Io(format!("read `{}`: {err}", entry_path.display()))
            })?;
            let package = JsToolPackage::new(manifest, entry_js)?;
            out.insert(
                (
                    package.manifest.plugin_id.clone(),
                    package.manifest.version.clone(),
                ),
                Arc::new(package),
            );
        }
    }
    Ok(())
}

/// 单个 JS 工具包的工具适配器。
pub struct JsToolAdapter {
    descriptor: ToolDescriptor,
    package: Arc<JsToolPackage>,
    primitives: Arc<HostPrimitives>,
    engine: Option<Arc<CoreEngine>>,
}

impl JsToolAdapter {
    /// 以包清单、宿主原语与可选决策门引擎构造适配器。
    pub fn new(
        package: Arc<JsToolPackage>,
        primitives: Arc<HostPrimitives>,
        engine: Option<Arc<CoreEngine>>,
    ) -> Self {
        let descriptor = package.to_descriptor();
        Self {
            descriptor,
            package,
            primitives,
            engine,
        }
    }
}

#[async_trait]
impl Tool for JsToolAdapter {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn supports_ephemeral_read_only(&self) -> bool {
        self.package.trusted_ephemeral_read_only()
    }

    async fn execute(
        &self,
        ctx: ToolExecContext,
        arguments: Value,
    ) -> Result<ToolExecOutput, ToolError> {
        let arguments_json = serde_json::to_string(&arguments)
            .map_err(|err| ToolError::InvalidArguments(err.to_string()))?;
        let arguments_json = escape_js_line_separators(&arguments_json);
        let source = format!("const args = {arguments_json};\n{}", self.package.entry_js);
        let limits = &self.package.manifest.limits;
        let config = SandboxConfig {
            timeout: Duration::from_millis(limits.timeout_ms),
            heap_bytes: (limits.heap_mb as usize) * 1024 * 1024,
            stack_limit: 256 * 1024,
            native_depth_limit: 32,
            stack_bytes: 4 << 20,
            max_json_depth: 64,
            max_json_bytes: 4 << 20,
            max_output_bytes: 8 * 1024,
            filename: format!("{}.js", self.package.manifest.wire_name),
            expose_console: false,
        };
        let pending_decision: Arc<Mutex<Option<EscalationRequest>>> = Arc::new(Mutex::new(None));
        let bridge: Arc<dyn SandboxBridge> = Arc::new(PrimitiveBridge {
            host: Arc::clone(&self.primitives),
            ctx: PrimitiveContext::from_tool_exec_ctx(&ctx),
            engine: self.engine.clone(),
            pending_decision: Arc::clone(&pending_decision),
            calls: AtomicUsize::new(0),
            semaphore: Arc::new(Semaphore::new(4)),
        });
        let outcome = run_script(config, &source, bridge, ctx.cancel.clone()).await;
        match outcome.result {
            Ok(value) => {
                let (is_error, exit_code, output_value) = unwrap_tool_result_envelope(value);
                let rendered = serde_json::to_string(&output_value)
                    .map_err(|err| ToolError::Execution(err.to_string()))?;
                let output = payload_or_cas(&ctx, &rendered, "application/json").await?;
                Ok(ToolExecOutput::Completed {
                    is_error,
                    output,
                    exit_code,
                })
            }
            Err(error) => {
                if let Some(abort) = outcome.abort {
                    let reason = match abort {
                        SandboxAbort::Timeout => AbortReason::Timeout,
                        SandboxAbort::Cancelled => AbortReason::Cancelled,
                    };
                    let partial =
                        serde_json::to_string(&error).unwrap_or_else(|_| error.to_string());
                    let partial_output = payload_or_cas(&ctx, &partial, "application/json")
                        .await
                        .ok();
                    return Ok(ToolExecOutput::Aborted {
                        reason,
                        partial_output,
                    });
                }
                if error.code == "DECISION_REQUIRED"
                    && let Some(escalation) = pending_decision
                        .lock()
                        .expect("pending decision lock poisoned")
                        .take()
                {
                    return Ok(ToolExecOutput::NeedsDecision(escalation));
                }
                let rendered = serde_json::to_string(&error).unwrap_or_else(|_| error.to_string());
                let output = payload_or_cas(&ctx, &rendered, "application/json").await?;
                Ok(ToolExecOutput::Completed {
                    is_error: true,
                    output,
                    exit_code: Some(1),
                })
            }
        }
    }
}

/// 解包通用可选信封；普通 JS 返回值保持原有 `is_error=false` / `exit_code=0` 语义。
fn unwrap_tool_result_envelope(value: Value) -> (bool, Option<i32>, Value) {
    let Some(envelope) = value
        .as_object()
        .and_then(|object| object.get(TOOL_RESULT_ENVELOPE_KEY))
        .and_then(|envelope| envelope.as_object())
    else {
        return (false, Some(0), value);
    };
    let is_error = envelope
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exit_code = envelope
        .get("exit_code")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok());
    let output = envelope.get("output").cloned().unwrap_or(Value::Null);
    (is_error, exit_code, output)
}

async fn payload_or_cas(
    ctx: &ToolExecContext,
    text: &str,
    content_type: &str,
) -> Result<PayloadOrCas, ToolError> {
    if text.len() > CAS_INLINE_THRESHOLD_BYTES {
        let cas_ref = ctx
            .cas
            .put_bytes(text.as_bytes(), content_type)
            .await
            .map_err(|err| ToolError::Execution(err.to_string()))?;
        Ok(PayloadOrCas::Cas(cas_ref))
    } else {
        Ok(PayloadOrCas::Inline {
            text: text.to_owned(),
        })
    }
}

fn escape_js_line_separators(json: &str) -> String {
    json.replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

struct PrimitiveBridge {
    host: Arc<HostPrimitives>,
    ctx: PrimitiveContext,
    engine: Option<Arc<CoreEngine>>,
    pending_decision: Arc<Mutex<Option<EscalationRequest>>>,
    calls: AtomicUsize,
    semaphore: Arc<Semaphore>,
}

impl PrimitiveBridge {
    fn store_escalation(&self, escalation: EscalationRequest) {
        let mut pending = self
            .pending_decision
            .lock()
            .expect("pending decision lock poisoned");
        if pending.is_none() {
            *pending = Some(escalation);
        }
    }
}

#[async_trait]
impl SandboxBridge for PrimitiveBridge {
    fn namespaces(&self) -> Vec<BridgeNamespace> {
        vec![BridgeNamespace::new(
            "host",
            HOST_PRIMITIVES.iter().copied(),
        )]
    }

    async fn call(
        &self,
        namespace: &str,
        method: &str,
        arguments: Value,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<Value, BridgeError> {
        if namespace != "host" {
            return Err(BridgeError::new(
                "BRIDGE_UNAVAILABLE",
                format!("host bridge has no namespace `{namespace}`"),
            ));
        }
        let count = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if count > 16 {
            return Err(BridgeError::new(
                "MAX_NESTED_CALLS_EXCEEDED",
                format!("host primitive call {count} exceeds the limit of 16"),
            ));
        }
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|err| BridgeError::new("BRIDGE_CLOSED", err.to_string()))?;
        let side_effect = primitive_side_effect(method);
        let wire_name = format!("host.{method}");
        if let Some(engine) = &self.engine {
            let gate = engine.decision_gate();
            if side_effect != SideEffectClass::ReadOnly || gate.inspects_read_only() {
                let verdict = gate
                    .evaluate(GateRequest {
                        thread_id: self.ctx.thread_id.clone(),
                        tool_call_id: Some(self.ctx.tool_call_id.clone()),
                        wire_name: Some(wire_name.clone()),
                        side_effect,
                        summary: json!({
                            "primitive": wire_name,
                            "arguments": arguments,
                        }),
                    })
                    .await
                    .map_err(|err| BridgeError::new("GATE_ERROR", err.to_string()))?;
                match verdict {
                    GateVerdict::Allow { .. } => {}
                    GateVerdict::Deny { reason } => {
                        return Err(BridgeError {
                            code: "PERMISSION_DENIED".into(),
                            message: reason.clone(),
                            details: Some(json!({ "tool": wire_name, "reason": reason })),
                        });
                    }
                    GateVerdict::Suspend(escalation) => {
                        let summary = escalation.violation_summary.clone();
                        self.store_escalation(escalation);
                        return Err(decision_required_error(&wire_name, side_effect, summary));
                    }
                }
            }
        }
        let primitive_ctx = PrimitiveContext {
            cancel,
            ..self.ctx.clone()
        };
        match self.dispatch(&primitive_ctx, method, arguments).await {
            Ok(value) => Ok(value),
            Err(PrimitiveError::DecisionRequired(escalation)) => {
                let escalation = *escalation;
                let summary = escalation.violation_summary.clone();
                self.store_escalation(escalation);
                Err(decision_required_error(&wire_name, side_effect, summary))
            }
            Err(error) => Err(BridgeError {
                code: error.code().into(),
                message: error.to_string(),
                details: Some(error.to_json()),
            }),
        }
    }
}

impl PrimitiveBridge {
    async fn dispatch(
        &self,
        ctx: &PrimitiveContext,
        method: &str,
        arguments: Value,
    ) -> Result<Value, PrimitiveError> {
        let to_json = |value: Value| Ok(value);
        match method {
            "exec" => {
                let request: ExecArgs =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let response = self.host.exec(ctx, request).await?;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.read" => {
                let request: FsReadRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let response = self.host.fs_read(ctx, request).await?;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.write" => {
                let request: FsWriteRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let response = self.host.fs_write(ctx, request).await?;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.stat" => {
                let request: FsStatRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let host = Arc::clone(&self.host);
                let ctx = ctx.clone();
                let response = tokio::task::spawn_blocking(move || host.fs_stat(&ctx, request))
                    .await
                    .map_err(|err| {
                        PrimitiveError::Exec(format!("fs.stat blocking task failed: {err}"))
                    })??;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.list" => {
                let request: FsListRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let host = Arc::clone(&self.host);
                let ctx = ctx.clone();
                let response = tokio::task::spawn_blocking(move || host.fs_list(&ctx, request))
                    .await
                    .map_err(|err| {
                        PrimitiveError::Exec(format!("fs.list blocking task failed: {err}"))
                    })??;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.glob" => {
                let request: FsGlobRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let host = Arc::clone(&self.host);
                let ctx = ctx.clone();
                let response = tokio::task::spawn_blocking(move || host.fs_glob(&ctx, request))
                    .await
                    .map_err(|err| {
                        PrimitiveError::Exec(format!("fs.glob blocking task failed: {err}"))
                    })??;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "fs.search" => {
                let request: FsSearchRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let host = Arc::clone(&self.host);
                let ctx = ctx.clone();
                let response = tokio::task::spawn_blocking(move || host.fs_search(&ctx, request))
                    .await
                    .map_err(|err| {
                        PrimitiveError::Exec(format!("fs.search blocking task failed: {err}"))
                    })??;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "cas.get" => {
                let request: CasGetRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let response = self.host.cas_get(ctx, request).await?;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            "cas.put" => {
                let request: CasPutRequest =
                    parse_json_argument(arguments).map_err(PrimitiveError::InvalidArgument)?;
                let response = self.host.cas_put(ctx, request).await?;
                to_json(
                    serde_json::to_value(response)
                        .map_err(|err| PrimitiveError::InvalidArgument(err.to_string()))?,
                )
            }
            other => Err(PrimitiveError::InvalidArgument(format!(
                "unknown host primitive `{other}`"
            ))),
        }
    }
}

fn primitive_side_effect(method: &str) -> SideEffectClass {
    match method {
        "exec" => SideEffectClass::ExternalSideEffect,
        "fs.write" => SideEffectClass::ProjectWrite,
        _ => SideEffectClass::ReadOnly,
    }
}

fn decision_required_error(tool: &str, side_effect: SideEffectClass, reason: Value) -> BridgeError {
    BridgeError {
        code: "DECISION_REQUIRED".into(),
        message: "decision required; call this tool directly at top-level to request approval"
            .into(),
        details: Some(json!({
            "tool": tool,
            "side_effect": side_effect,
            "reason": reason,
            "hint": "Call this tool directly at top-level to request approval.",
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_read_only_js_tools_receive_trusted_ephemeral_capability() {
        let packages = embedded_packages();
        for wire_name in ["read", "glob", "grep"] {
            let package = packages
                .iter()
                .find(|package| package.manifest.wire_name == wire_name)
                .unwrap_or_else(|| panic!("embedded `{wire_name}` package is missing"));
            assert!(
                package.trusted_ephemeral_read_only(),
                "embedded `{wire_name}` must be eligible for ephemeral compaction execution"
            );
        }
        for package in &packages {
            if !matches!(
                package.manifest.wire_name.as_str(),
                "read" | "glob" | "grep"
            ) {
                assert!(
                    !package.trusted_ephemeral_read_only(),
                    "other embedded JS tools must not inherit ephemeral capability"
                );
            }
        }
    }
}
