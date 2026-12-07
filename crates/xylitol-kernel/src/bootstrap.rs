use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::composition::{BuildAgentOptions, build_agent};
use xylitol_official_plugin_config::loader::load_app_config_detailed_with;
use xylitol_official_plugin_config::types::PermissionConfig;
use xylitol_official_plugin_obs as timing;
use xylitol_official_plugin_session::LogSessionStore;
use xylitol_plugin_sdk::XySessionStore;
use xylitol_plugin_sdk::config_section::SectionBinding;
use xylitol_plugin_sdk::model::{XyModelMeta, default_input_modalities};
use xylitol_runtime::agent::ModelRegistry;
use xylitol_runtime::agent::model::resolver;
use xylitol_runtime::permission::{FilesystemRules, NetworkRules, PermissionRules, ProcessRules};

pub(crate) fn process_get_env(k: &str) -> Option<String> {
    if let Ok(v) = std::env::var(k) {
        return Some(v);
    }
    if k == "HOME" {
        return dirs::home_dir().map(|p| p.to_string_lossy().into_owned());
    }
    None
}

pub use xylitol_runtime::driver::EnvLookup;

pub(crate) fn default_env() -> EnvLookup {
    std::sync::Arc::new(process_get_env)
}

pub(crate) fn xylitol_home_dir(get_env: &impl Fn(&str) -> Option<String>) -> PathBuf {
    get_env("HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".xylitol")
}

fn block_on<T>(fut: impl std::future::Future<Output = T>) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(fut)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build bootstrap current-thread runtime")
            .block_on(fut),
    }
}

pub struct BootstrapInput {
    pub config_path: Option<std::path::PathBuf>,
    pub env: Option<EnvLookup>,
    pub fake_script: Option<crate::provider::factory::FakeScriptHandle>,
    pub obs_gate: Option<xylitol_plugin_sdk::ObsGate>,
    pub session: Option<String>,
    pub cwd: Option<std::path::PathBuf>,
    pub model: Option<String>,
    pub trust_override: Option<bool>,
    pub interactive: bool,
    pub caller: &'static str,
    pub ephemeral_sessions: bool,
    pub static_tools: Vec<Arc<dyn xylitol_plugin_sdk::XyTool>>,
    pub agent_profile: Option<String>,
}

#[derive(Debug)]
pub enum BootstrapWarning {
    ModelEntrySkipped(String),
    NoApiKey { provider: String },
    ProjectNotTrusted { reason: String },
    CodemodeRunCodeIgnored,
    RestoringSession { session: String, path: String },
    ModelResolutionWarning(String),
    ModelResolutionFailed(String),
}

pub const UNSET_MODEL_DISPLAY: &str = "NOT-SET";

pub struct BootstrappedAgent {
    pub(crate) agent: xylitol_runtime::agent::AgentRuntime,
    pub session_id: String,
    pub warnings: Vec<BootstrapWarning>,
    pub store: Arc<dyn xylitol_plugin_sdk::XySessionStore>,
    pub mcp_servers: Option<Vec<crate::mcp_spec::McpServerSpec>>,
    pub project_trusted: bool,
    tool_features: crate::driver::ToolFeatures,
    driver_context: crate::driver::DriverContext,
    trust_audit: xylitol_runtime::TrustAuditConfig,
    agent_profile: Option<String>,
    agent_profile_fingerprint: Option<String>,
}

pub struct BootstrappedRuntime {
    pub driver: crate::driver::XyInProcessDriver,
    pub session_id: String,
    pub warnings: Vec<BootstrapWarning>,
    pub mcp_servers: Option<Vec<crate::mcp_spec::McpServerSpec>>,
    pub project_trusted: bool,
}

fn block_on_bootstrap_task<T>(
    operation: &'static str,
    task: impl Future<Output = T> + Send + 'static,
) -> Option<T>
where
    T: Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current()
        && handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
    {
        return Some(tokio::task::block_in_place(|| handle.block_on(task)));
    }

    let worker = std::thread::Builder::new()
        .name("xy-bootstrap-sync".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map(|runtime| runtime.block_on(task))
        });

    match worker {
        Ok(worker) => match worker.join() {
            Ok(Ok(value)) => Some(value),
            Ok(Err(error)) => {
                log::warn!("bootstrap async operation failed operation={operation} error={error}");
                None
            }
            Err(_) => {
                log::warn!("bootstrap async operation panicked operation={operation}");
                None
            }
        },
        Err(error) => {
            log::warn!("bootstrap async worker failed operation={operation} error={error}");
            None
        }
    }
}

#[derive(Default)]
struct RestoredSessionMetadata {
    thinking_level: Option<String>,
    session_name: Option<String>,
}

async fn load_restored_session_metadata(
    store: Arc<dyn xylitol_plugin_sdk::XySessionStore>,
    session_id: String,
) -> RestoredSessionMetadata {
    let thinking_level = if !store.exists(&session_id).await {
        None
    } else {
        match store.build_session_context(&session_id).await {
            Ok(context) => Some(context.thinking_level),
            Err(error) => {
                log::warn!(
                    "session thinking restore skipped session_id={} error={error}",
                    session_id
                );
                None
            }
        }
    };
    let session_name = match store.get_session_name(&session_id).await {
        Ok(name) => name,
        Err(error) => {
            log::warn!(
                "observability session-name load skipped session_id={} error={error}",
                session_id
            );
            None
        }
    };
    RestoredSessionMetadata {
        thinking_level,
        session_name,
    }
}

impl BootstrappedAgent {
    pub fn into_runtime(mut self) -> BootstrappedRuntime {
        let restored_session = block_on_bootstrap_task(
            "restore session metadata",
            load_restored_session_metadata(Arc::clone(&self.store), self.session_id.clone()),
        )
        .unwrap_or_default();
        self.agent
            .bind_session(self.session_id.clone())
            .expect("bootstrap bind_session");
        if let Some(level) = restored_session.thinking_level {
            self.agent.restore_thinking_level(level);
        }
        if let Some(name) = restored_session.session_name {
            self.agent.set_session_name_fact(Some(name.clone()));
            xylitol_official_plugin_provider_openai::provider::set_obs_session_name(Some(
                name.as_str(),
            ));
        }
        let mcp_ids = self
            .mcp_servers
            .as_ref()
            .map(|servers| servers.iter().map(|server| server.name.clone()).collect())
            .unwrap_or_default();
        let codemode_ignored = !self.tool_features.codemode_enabled
            && xylitol_plugin_sdk::run_code_selected(&self.tool_features.tool_selection);
        let mut driver = crate::driver::assemble_session_driver(
            self.agent,
            self.store,
            self.tool_features,
            self.driver_context,
            mcp_ids,
            xylitol_plugin_sdk::session::SessionProfile {
                name: self.agent_profile,
                fingerprint: self.agent_profile_fingerprint,
            },
        );
        if codemode_ignored {
            self.warnings.push(BootstrapWarning::CodemodeRunCodeIgnored);
        }
        driver.set_trust_audit_config(self.trust_audit);
        let todo_gw = driver.todo_gateway();
        let sid = self.session_id.clone();
        let _ = block_on_bootstrap_task("bind todo session", async move {
            todo_gw.bind_session(Some(sid)).await;
            Ok::<(), String>(())
        });
        BootstrappedRuntime {
            driver,
            session_id: self.session_id,
            warnings: self.warnings,
            mcp_servers: self.mcp_servers,
            project_trusted: self.project_trusted,
        }
    }

    pub fn into_driver(self) -> crate::driver::XyInProcessDriver {
        self.into_runtime().driver
    }
}

pub struct ResolvedAssembly {
    pub model_registry: ModelRegistry,
    pub env: Option<EnvLookup>,
    pub fake_script: Option<crate::provider::factory::FakeScriptHandle>,
    pub obs_gate: Option<xylitol_plugin_sdk::ObsGate>,
    pub system_prompt: Option<String>,
    pub context_files: Vec<(String, String)>,
    pub append_system_prompt: Vec<String>,
    pub skills: Vec<xylitol_plugin_sdk::resource::SkillInfo>,
    pub cwd: String,
    pub compaction_settings: Option<xylitol_runtime::agent::compaction::CompactionSettings>,
    pub permission: Option<Arc<dyn xylitol_plugin_sdk::XyPermission>>,
    pub steering_mode: xylitol_runtime::agent::QueueMode,
    pub follow_up_mode: xylitol_runtime::agent::QueueMode,
    pub default_profile_model: Option<String>,
    pub session_id: String,
    pub session_file_exists: bool,
    pub warnings: Vec<BootstrapWarning>,
    pub mcp_servers: Option<Vec<crate::mcp_spec::McpServerSpec>>,
    pub hooks_config: xylitol_official_plugin_hooks::HooksConfig,
    pub default_thinking_level: Option<String>,
    pub thinking_budgets: Option<xylitol_plugin_sdk::model::ThinkingBudgets>,
    pub batch_mode: xylitol_plugin_sdk::XyBatchMode,
    pub max_steps_per_turn: Option<u32>,
    pub stage_name_config: xylitol_runtime::agent::stage_name::StageNameConfig,
    pub tool_features: crate::driver::ToolFeatures,
    pub project_trusted: bool,
    pub trust_audit: xylitol_runtime::TrustAuditConfig,
    pub agent_profile: Option<String>,
    pub agent_profile_fingerprint: Option<String>,
}

impl ResolvedAssembly {
    pub fn into_build_options(self) -> BuildAgentOptions {
        BuildAgentOptions {
            model_registry: self.model_registry,
            env: self.env.clone(),
            fake_script: self.fake_script.clone(),
            obs_gate: self.obs_gate,
            system_prompt: self.system_prompt,
            context_files: self.context_files,
            append_system_prompt: self.append_system_prompt,
            skills: self.skills,
            cwd: self.cwd,
            compaction_settings: self.compaction_settings,
            permission: self.permission,
            steering_mode: self.steering_mode,
            follow_up_mode: self.follow_up_mode,
            event_sink: None,
            hooks_config: self.hooks_config,
            batch_mode: self.batch_mode,
        }
    }
}

#[derive(Debug)]
pub enum BootstrapError {
    ConfigLoadFailed(String),
    ConfigLoadedZeroModels,
    NoModelsAvailable,
    BuildFailed(String),
    KernelFailed(String),
    AgentProfileNotFound(String),
    SessionValidation(String),
}

impl BootstrapError {
    fn message(&self) -> String {
        match self {
            BootstrapError::ConfigLoadFailed(e) => format!("config load failed: {e}"),
            BootstrapError::BuildFailed(e) => format!("agent build failed: {e}"),
            BootstrapError::KernelFailed(e) => format!("kernel boot failed: {e}"),
            other => other.static_message(),
        }
    }

    fn static_message(&self) -> String {
        match self {
            BootstrapError::ConfigLoadedZeroModels => {
                "config file present but loaded 0 models (check `models:` vs `model:` typo; \
                 see `xylitol config schema`)"
                    .to_string()
            }
            BootstrapError::NoModelsAvailable => "no models available".to_string(),
            BootstrapError::AgentProfileNotFound(name) => {
                format!("agent profile `{name}` not found (check `agents.profiles` in config)")
            }
            BootstrapError::SessionValidation(message) => message.clone(),
            _ => String::new(),
        }
    }
}

impl std::fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for BootstrapError {}

struct ProfileAssembly {
    name: Option<String>,
    fingerprint: Option<String>,
    system_prompt: Option<String>,
    model: Option<String>,
    tools: Vec<String>,
}

fn profile_fingerprint(
    system_prompt: Option<&str>,
    model: Option<&str>,
    tools: &[String],
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(system_prompt.unwrap_or(""));
    hasher.update(b"\0");
    hasher.update(model.unwrap_or(""));
    hasher.update(b"\0");
    for tool in tools {
        hasher.update(tool.as_bytes());
        hasher.update(b"\0");
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn resolve_profile_assembly(
    app_config: Option<&xylitol_official_plugin_config::types::AppConfig>,
    agent_profile: Option<&str>,
) -> Result<ProfileAssembly, BootstrapError> {
    let resolved = match agent_profile {
        Some(name) => {
            let Some(cfg) = app_config else {
                return Err(BootstrapError::AgentProfileNotFound(name.to_string()));
            };
            let agents = xylitol_official_plugin_config::types::AgentsConfig::try_from_sections(
                &cfg.sections,
            )
            .map_err(|e| BootstrapError::ConfigLoadFailed(e.to_string()))?
            .unwrap_or_default();
            if !agents.profiles.contains_key(name) {
                return Err(BootstrapError::AgentProfileNotFound(name.to_string()));
            }
            Some(
                cfg.resolve_profile(name)
                    .map_err(|e| BootstrapError::ConfigLoadFailed(e.to_string()))?,
            )
        }
        None => app_config.and_then(|cfg| cfg.resolve_default_profile().ok()),
    };
    let system_prompt = resolved
        .as_ref()
        .and_then(|profile| profile.system_prompt.clone());
    let model = resolved.as_ref().map(|profile| profile.model_id.clone());
    let tools = resolved
        .as_ref()
        .map(|profile| profile.tools.clone())
        .unwrap_or_default();
    let fingerprint = resolved
        .as_ref()
        .map(|_| profile_fingerprint(system_prompt.as_deref(), model.as_deref(), &tools));
    Ok(ProfileAssembly {
        name: agent_profile.map(str::to_string),
        fingerprint,
        system_prompt,
        model,
        tools,
    })
}

pub(crate) fn build_model_registry(
    app_config: Option<&xylitol_official_plugin_config::types::AppConfig>,
    warnings: &mut Vec<BootstrapWarning>,
) -> ModelRegistry {
    let mut model_registry = ModelRegistry::new();
    let Some(cfg) = app_config else {
        return model_registry;
    };
    let mut missing_key_providers = std::collections::BTreeSet::new();
    let models: xylitol_official_plugin_config::types::ModelsConfig =
        match xylitol_official_plugin_config::types::ModelsConfig::try_from_sections(&cfg.sections)
        {
            Ok(Some(models)) => models,
            Ok(None) => Default::default(),
            Err(e) => {
                warnings.push(BootstrapWarning::ModelEntrySkipped(format!("models: {e}")));
                return model_registry;
            }
        };
    for (alias, entry) in &models.entries {
        let api_key = entry.normalized_api_key();
        if api_key.is_empty() {
            missing_key_providers.insert(entry.provider.provider_name().to_string());
        }
        match entry.to_model_meta(alias).map_err(|e| e.to_string()) {
            Ok(meta) => {
                let modalities = entry
                    .resolved_input_modalities()
                    .unwrap_or_else(|_| default_input_modalities(entry.provider));
                model_registry.register_with_modalities(meta, modalities);
            }
            Err(e) => warnings.push(BootstrapWarning::ModelEntrySkipped(format!(
                "models.{alias}: {e}"
            ))),
        }
    }
    for provider in missing_key_providers {
        warnings.push(BootstrapWarning::NoApiKey { provider });
    }
    model_registry
}

fn restore_session(
    input: &BootstrapInput,
    agent_home: &Path,
    cwd: &str,
    warnings: &mut Vec<BootstrapWarning>,
) -> Result<bool, BootstrapError> {
    let sessions_dir = agent_home.join("sessions");
    let session_mgr = if input.ephemeral_sessions {
        LogSessionStore::in_memory()
    } else {
        std::fs::create_dir_all(&sessions_dir).ok();
        LogSessionStore::new(sessions_dir.clone())
    };
    let session_file_exists = match input.session.as_deref() {
        Some(session_id) if session_mgr.exists_sync(session_id) => {
            verify_existing_session(&session_mgr, session_id, cwd)?;
            true
        }
        _ => false,
    };
    warn_restoring_session(
        input,
        session_file_exists,
        &sessions_dir.display().to_string(),
        warnings,
    );
    Ok(session_file_exists)
}

fn warn_restoring_session(
    input: &BootstrapInput,
    session_file_exists: bool,
    sessions_dir: &str,
    warnings: &mut Vec<BootstrapWarning>,
) {
    if let Some(ref session_arg) = input.session
        && session_file_exists
    {
        warnings.push(BootstrapWarning::RestoringSession {
            session: session_arg.clone(),
            path: sessions_dir.to_string(),
        });
    }
}

fn verify_existing_session(
    session_mgr: &LogSessionStore,
    session_id: &str,
    cwd: &str,
) -> Result<(), BootstrapError> {
    if !session_mgr.exists_sync(session_id) {
        return Ok(());
    }
    block_on(session_mgr.load_validated(session_id, cwd))
        .map_err(|error| BootstrapError::SessionValidation(error.to_string()))?;
    Ok(())
}

fn log_context_files(context_files: &[(String, String)]) {
    for (path, content) in context_files {
        log::debug!(
            "context file discovered context_file={} bytes={}",
            path,
            content.len()
        );
    }
}

fn build_permission_engine(
    app_config: Option<&xylitol_official_plugin_config::types::AppConfig>,
) -> Option<std::sync::Arc<dyn xylitol_plugin_sdk::XyPermission>> {
    app_config.and_then(|cfg| {
        let security =
            xylitol_official_plugin_config::types::SecurityConfig::try_from_sections(&cfg.sections)
                .ok()
                .flatten();
        security.and_then(|sc| {
            sc.permission
                .as_ref()
                .filter(|pc| pc.enabled)
                .map(build_permission_from_config)
        })
    })
}

fn resolve_project_trust(
    agent_home: &Path,
    cwd: &str,
    input: &BootstrapInput,
    trust_audit: &xylitol_runtime::TrustAuditConfig,
    warnings: &mut Vec<BootstrapWarning>,
) -> bool {
    let trust_manager =
        xylitol_runtime::trust::TrustManager::with_audit(agent_home, trust_audit.clone());
    let trust_cwd = cwd.to_string();
    let audit = xylitol_runtime::TrustAuditContext::new(
        xylitol_runtime::TrustActor::Cli,
        xylitol_runtime::TrustSource::Startup,
    );
    let trust_resolution = xylitol_runtime::trust::resolve_project_trusted(
        &trust_manager,
        cwd,
        input.trust_override,
        xylitol_runtime::trust::DefaultProjectTrust::default(),
        input.interactive,
        &audit,
        |options| {
            if input.interactive {
                xylitol_runtime::trust::prompt_trust_options_stdio(&trust_cwd, options)
            } else {
                None
            }
        },
    );
    let project_trusted = trust_resolution.trusted;
    if !project_trusted {
        warnings.push(BootstrapWarning::ProjectNotTrusted {
            reason: match trust_resolution.reason {
                xylitol_runtime::trust::TrustReason::Override => "overridden via --no-trust".into(),
                xylitol_runtime::trust::TrustReason::Store => "denied in trust store".into(),
                xylitol_runtime::trust::TrustReason::FallbackNoUi => {
                    "no interactive prompt available".into()
                }
                _ => "policy".into(),
            },
        });
    }
    project_trusted
}

struct ResourceBundle {
    context_files: Vec<(String, String)>,
    loader_system_prompt: Option<String>,
    append_system_prompt: Vec<String>,
    skills: Vec<xylitol_plugin_sdk::resource::SkillInfo>,
}

fn load_resources(agent_home: &Path, cwd_path: &Path, project_trusted: bool) -> ResourceBundle {
    let loader_cwd = if project_trusted {
        cwd_path.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let loader =
        xylitol_runtime::resource::DefaultResourceLoader::new(loader_cwd, agent_home.to_path_buf());
    let context_files = loader
        .get_agents_files()
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.content.clone()))
        .collect();
    let loader_system_prompt = loader.get_system_prompt().map(String::from);
    let append_system_prompt = loader.get_append_system_prompt().to_vec();
    let skills = loader.get_skills().0.to_vec();
    ResourceBundle {
        context_files,
        loader_system_prompt,
        append_system_prompt,
        skills,
    }
}

struct RuntimeSettingsBundle {
    compaction_settings: Option<xylitol_runtime::agent::compaction::CompactionSettings>,
    steering_mode: xylitol_runtime::agent::QueueMode,
    follow_up_mode: xylitol_runtime::agent::QueueMode,
    default_thinking_level: Option<String>,
    thinking_budgets: Option<xylitol_plugin_sdk::model::ThinkingBudgets>,
}

fn load_runtime_settings(
    app_config: Option<&xylitol_official_plugin_config::types::AppConfig>,
    agent_home: &Path,
    cwd_path: &Path,
    project_trusted: bool,
) -> RuntimeSettingsBundle {
    let settings_cwd = if project_trusted {
        cwd_path.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let settings_mgr = xylitol_official_plugin_config::settings::SettingsManager::from_files(
        &settings_cwd,
        agent_home,
        project_trusted,
    );
    let compaction = {
        let from_settings = settings_mgr.get_settings().compaction.as_ref();
        let from_config = app_config.and_then(|c| {
            xylitol_plugin_sdk::compaction_config::XyCompactionSettingsConfig::try_from_sections(
                &c.sections,
            )
            .ok()
            .flatten()
        });
        Some(xylitol_plugin_sdk::merge_compaction_runtime(
            from_config.as_ref(),
            from_settings,
        ))
    };
    RuntimeSettingsBundle {
        compaction_settings: compaction,
        steering_mode: queue_mode_from_settings(settings_mgr.get_steering_mode()),
        follow_up_mode: queue_mode_from_settings(settings_mgr.get_follow_up_mode()),
        default_thinking_level: settings_mgr.get_settings().default_thinking_level.clone(),
        thinking_budgets: settings_mgr.get_thinking_budgets().map(Into::into),
    }
}

fn resolve_tool_features(
    app_config: Option<&xylitol_official_plugin_config::types::AppConfig>,
    profile_tools: Vec<String>,
) -> crate::driver::ToolFeatures {
    let mut features = app_config
        .map(crate::driver::ToolFeatures::from_config)
        .unwrap_or_default();
    if !profile_tools.is_empty() {
        features.tool_selection = profile_tools;
    }
    features
}

pub fn build_permission_from_config(
    pc: &PermissionConfig,
) -> Arc<dyn xylitol_plugin_sdk::XyPermission> {
    xylitol_runtime::permission::build_permission(&PermissionRules {
        enabled: pc.enabled,
        filesystem: FilesystemRules {
            read_allowed: pc.filesystem.read_allowed.clone(),
            write_allowed: pc.filesystem.write_allowed.clone(),
            write_denied: pc.filesystem.write_denied.clone(),
        },
        network: NetworkRules {
            allowed_domains: pc.network.allowed_domains.clone(),
            denied_domains: pc.network.denied_domains.clone(),
        },
        process: ProcessRules {
            allowed_paths: pc.process.allowed_paths.clone(),
        },
    })
}

pub fn resolve_assembly(input: &BootstrapInput) -> Result<ResolvedAssembly, BootstrapError> {
    let env = input.env.clone().unwrap_or_else(default_env);
    let cwd = input.cwd.clone();
    resolve_assembly_with(
        input,
        move |k| env(k),
        cwd.or_else(|| std::env::current_dir().ok()).as_deref(),
    )
}

pub fn resolve_assembly_with(
    input: &BootstrapInput,
    get_env: impl Fn(&str) -> Option<String>,
    cwd: Option<&Path>,
) -> Result<ResolvedAssembly, BootstrapError> {
    let cli_config_path = input.config_path.as_deref();
    let mut warnings: Vec<BootstrapWarning> = Vec::new();

    let loaded = match load_app_config_detailed_with(
        cli_config_path,
        &get_env,
        cwd,
        &crate::config_sections::all(),
    ) {
        Ok(loaded) => loaded,
        Err(e) => return Err(BootstrapError::ConfigLoadFailed(e.to_string())),
    };
    let from_yaml_layers = loaded.from_yaml_layers;
    let app_config = Some(loaded.config);
    timing::time("config.load");

    let mut warnings_for_registry = Vec::new();
    let model_registry = build_model_registry(app_config.as_ref(), &mut warnings_for_registry);
    warnings.extend(warnings_for_registry);

    if from_yaml_layers && model_registry.is_empty() {
        return Err(BootstrapError::ConfigLoadedZeroModels);
    }

    timing::time("model_registry.load");

    if model_registry.is_empty() {
        return Err(BootstrapError::NoModelsAvailable);
    }

    let agent_home = xylitol_home_dir(&get_env);
    let cwd_path = cwd
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let cwd = cwd_path.to_string_lossy().to_string();
    let session_file_exists = restore_session(input, &agent_home, &cwd, &mut warnings)?;
    timing::time("session.restore");

    let profile = resolve_profile_assembly(app_config.as_ref(), input.agent_profile.as_deref())?;
    let config_system_prompt = profile.system_prompt;
    let default_profile_model = profile.model;
    let profile_tools = profile.tools;

    let trust_config = app_config
        .as_ref()
        .and_then(|c| {
            xylitol_official_plugin_config::types::TrustConfig::try_from_sections(&c.sections)
                .ok()
                .flatten()
        })
        .unwrap_or_default();
    let trust_audit = xylitol_runtime::TrustAuditConfig {
        enabled: trust_config.audit,
        max_bytes: trust_config.audit_max_bytes,
        keep_files: trust_config.audit_keep_files,
        retention_days: trust_config.audit_retention_days,
    };
    let project_trusted =
        resolve_project_trust(&agent_home, &cwd, input, &trust_audit, &mut warnings);

    let resources = load_resources(&agent_home, &cwd_path, project_trusted);
    let context_files = resources.context_files;
    let loader_system_prompt = resources.loader_system_prompt;
    let append_system_prompt = resources.append_system_prompt;
    let skills = resources.skills;

    log::debug!(
        "resource discovery resolved caller={} trusted={} cwd={} context_files={} append_system_prompt={} loader_system_prompt={} skills={}",
        input.caller,
        project_trusted,
        cwd,
        context_files.len(),
        append_system_prompt.len(),
        loader_system_prompt.is_some(),
        skills.len()
    );
    log_context_files(&context_files);

    let settings =
        load_runtime_settings(app_config.as_ref(), &agent_home, &cwd_path, project_trusted);
    let compaction_settings = settings.compaction_settings;
    let steering_mode = settings.steering_mode;
    let follow_up_mode = settings.follow_up_mode;
    let default_thinking_level = settings.default_thinking_level;
    let thinking_budgets = settings.thinking_budgets;

    let permission_engine = build_permission_engine(app_config.as_ref());

    let system_prompt = loader_system_prompt.or(config_system_prompt);

    let session_id = input
        .session
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    let mcp_servers =
        crate::mcp_spec::McpServerSpec::from_infra_list(app_config.as_ref().and_then(|c| {
            xylitol_official_plugin_mcp::McpServersSection::try_from_sections(&c.sections)
                .ok()
                .flatten()
                .map(|servers| servers.0)
        }));

    let hooks_config = app_config
        .as_ref()
        .map(|c| {
            xylitol_official_plugin_hooks::HooksConfig::try_from_sections(&c.sections)
                .unwrap_or_default()
                .unwrap_or_default()
        })
        .unwrap_or_default();

    let batch_mode = app_config
        .as_ref()
        .map(|c| {
            let tool_batch =
                xylitol_official_plugin_config::types::ToolBatchConfig::try_from_sections(
                    &c.sections,
                )
                .unwrap_or_default()
                .unwrap_or_default();
            xylitol_plugin_sdk::XyBatchMode::from(tool_batch.mode)
        })
        .unwrap_or_default();

    let max_steps_per_turn = app_config
        .as_ref()
        .and_then(|c| {
            xylitol_official_plugin_config::types::SessionConfig::try_from_sections(&c.sections)
                .ok()
                .flatten()
        })
        .and_then(|s| s.max_steps_per_turn);

    let stage_name_config = app_config
        .as_ref()
        .and_then(|c| {
            xylitol_official_plugin_config::types::SessionConfig::try_from_sections(&c.sections)
                .ok()
                .flatten()
        })
        .map(
            |session| xylitol_runtime::agent::stage_name::StageNameConfig {
                enabled: session.stage_name.enabled,
                target_cjk_chars: session.stage_name.target_cjk_chars,
                target_words: session.stage_name.target_words,
                max_title_bytes: session.stage_name.max_title_bytes,
                max_input_bytes: session.stage_name.max_input_bytes,
                max_output_tokens: session.stage_name.max_output_tokens,
                timeout_ms: session.stage_name.timeout_ms,
                provider: session.stage_name.provider.clone(),
                model: session.stage_name.model.clone(),
            },
        )
        .unwrap_or_default();

    Ok(ResolvedAssembly {
        model_registry,
        env: input.env.clone(),
        fake_script: input.fake_script.clone(),
        obs_gate: input.obs_gate.clone(),
        system_prompt,
        context_files,
        append_system_prompt,
        skills,
        cwd,
        compaction_settings,
        permission: permission_engine,
        steering_mode,
        follow_up_mode,
        default_profile_model,
        session_id,
        session_file_exists,
        warnings,
        mcp_servers,
        hooks_config,
        default_thinking_level,
        thinking_budgets,
        batch_mode,
        max_steps_per_turn,
        stage_name_config,
        tool_features: resolve_tool_features(app_config.as_ref(), profile_tools),
        project_trusted,
        trust_audit,
        agent_profile: profile.name,
        agent_profile_fingerprint: profile.fingerprint,
    })
}

pub fn bootstrap(input: BootstrapInput) -> Result<BootstrappedAgent, BootstrapError> {
    let env = input.env.clone().unwrap_or_else(default_env);
    let cwd = input.cwd.clone();
    bootstrap_with(
        input,
        move |k| env(k),
        cwd.or_else(|| std::env::current_dir().ok()).as_deref(),
    )
}

pub fn bootstrap_with(
    input: BootstrapInput,
    get_env: impl Fn(&str) -> Option<String>,
    cwd: Option<&Path>,
) -> Result<BootstrappedAgent, BootstrapError> {
    let model = input.model.clone();
    let static_tools = input.static_tools.clone();

    let mut assembly = resolve_assembly_with(&input, get_env, cwd)?;
    let session_id = assembly.session_id.clone();
    let mcp_servers = assembly.mcp_servers.clone();
    let default_thinking_level = assembly.default_thinking_level.clone();
    let thinking_budgets = assembly.thinking_budgets.clone();
    let max_steps_per_turn = assembly.max_steps_per_turn;
    let stage_name_config = assembly.stage_name_config.clone();
    let session_file_exists = assembly.session_file_exists;
    let tool_features = assembly.tool_features.clone();
    let trust_audit = assembly.trust_audit.clone();
    let agent_profile = assembly.agent_profile.clone();
    let agent_profile_fingerprint = assembly.agent_profile_fingerprint.clone();
    let project_trusted = assembly.project_trusted;
    let driver_context = crate::driver::DriverContext {
        project_root: std::path::PathBuf::from(&assembly.cwd),
        trusted: assembly.project_trusted,
        static_tools,
    };
    let target_model = model.or_else(|| assembly.default_profile_model.clone());
    let mut warnings = std::mem::take(&mut assembly.warnings);

    let mut agent = build_agent(assembly.into_build_options())
        .map_err(|e| BootstrapError::BuildFailed(e.to_string()))?;
    agent.set_stage_name_config(stage_name_config);

    if let Some(n) = max_steps_per_turn.filter(|&n| n >= 1) {
        agent.set_should_stop_after_step(Some(xylitol_runtime::agent::max_steps_stop_hook(n)));
    }

    timing::time("session.create");

    let mut requested_thinking_level = None;
    if let Some(mid) = target_model {
        let available_owned = agent.model_registry();
        let available: Vec<&XyModelMeta> = available_owned.list().iter().collect();
        match resolver::resolve_model(&mid, &available, None) {
            Ok(resolved) => {
                if let Some(ref warning) = resolved.warning {
                    warnings.push(BootstrapWarning::ModelResolutionWarning(warning.clone()));
                }
                let _ = block_on(agent.select_model(&resolved.model.id));
                requested_thinking_level = resolved.thinking_level;
            }
            Err(err) => {
                warnings.push(BootstrapWarning::ModelResolutionFailed(err.to_string()));
            }
        }
    }

    if !session_file_exists {
        agent.apply_default_thinking_level(default_thinking_level.as_deref());
    }
    if let Some(level) = requested_thinking_level
        && let Err(error) = block_on(agent.set_thinking_level(level.clone()))
    {
        log::warn!("bootstrap model:thinkingLevel rejected level={level} error={error}");
    }
    agent.set_thinking_budgets(thinking_budgets);

    let store = agent.session_store();

    Ok(BootstrappedAgent {
        agent,
        session_id,
        warnings,
        store,
        mcp_servers,
        project_trusted,
        tool_features,
        driver_context,
        trust_audit,
        agent_profile,
        agent_profile_fingerprint,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillsReloadReport {
    pub names: Vec<String>,
    pub count: usize,
}

pub async fn reload_skills(
    driver: &mut crate::driver::XyInProcessDriver,
    cwd: &std::path::Path,
    agent_dir: &std::path::Path,
    project_trusted: bool,
) -> SkillsReloadReport {
    let loader_cwd = if project_trusted {
        cwd.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let loader =
        xylitol_runtime::resource::DefaultResourceLoader::new(loader_cwd, agent_dir.to_path_buf());
    let skills = loader.get_skills().0.to_vec();
    let mut names: Vec<String> = skills.iter().map(|s| s.name.clone()).collect();
    names.sort();
    names.dedup();
    let report = SkillsReloadReport {
        count: names.len(),
        names,
    };
    driver.apply_skills(skills).await;
    report
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptContextReloadReport {
    pub context_file_count: usize,
    pub has_system_prompt: bool,
    pub append_count: usize,
}

pub async fn reload_prompt_context(
    driver: &mut crate::driver::XyInProcessDriver,
    cwd: &std::path::Path,
    agent_dir: &std::path::Path,
    project_trusted: bool,
    config_system_prompt: Option<String>,
) -> PromptContextReloadReport {
    let loader_cwd = if project_trusted {
        cwd.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let loader =
        xylitol_runtime::resource::DefaultResourceLoader::new(loader_cwd, agent_dir.to_path_buf());

    let context_files: Vec<(String, String)> = loader
        .get_agents_files()
        .iter()
        .map(|f| (f.path.to_string_lossy().into_owned(), f.content.clone()))
        .collect();
    let system_prompt = loader
        .get_system_prompt()
        .map(String::from)
        .or(config_system_prompt);
    let append_system_prompt = loader.get_append_system_prompt().to_vec();

    let report = PromptContextReloadReport {
        context_file_count: context_files.len(),
        has_system_prompt: system_prompt.is_some(),
        append_count: append_system_prompt.len(),
    };
    driver
        .apply_prompt_resources(context_files, system_prompt, append_system_prompt)
        .await;
    report
}

fn queue_mode_from_settings(
    mode: xylitol_official_plugin_config::settings::types::SteeringMode,
) -> xylitol_runtime::agent::QueueMode {
    match mode {
        xylitol_official_plugin_config::settings::types::SteeringMode::All => {
            xylitol_runtime::agent::QueueMode::All
        }
        xylitol_official_plugin_config::settings::types::SteeringMode::OneAtATime => {
            xylitol_runtime::agent::QueueMode::OneAtATime
        }
    }
}

#[cfg(test)]
#[path = "bootstrap_tests.rs"]
mod tests;
