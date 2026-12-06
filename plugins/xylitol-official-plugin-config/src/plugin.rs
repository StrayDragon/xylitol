use std::path::PathBuf;

use xylitol_plugin_sdk::rt::{Ctx, Plugin, Result};

use crate::loader::load_app_config_detailed;
use crate::loader::load_app_config_detailed_with;
use crate::types::AppConfig;

pub struct ConfigService {
    pub app: AppConfig,
    pub agent_dir: PathBuf,
    pub cwd: PathBuf,
    pub from_yaml_layers: bool,
    pub external_config_keys: std::sync::Mutex<Vec<String>>,
}

pub struct ConfigPlugin {
    pub config_path: Option<PathBuf>,
    pub sections: Vec<xylitol_plugin_sdk::config_section::ConfigSection>,
    pub env: Option<xylitol_plugin_sdk::EnvLookup>,
    pub cwd: Option<PathBuf>,
}

impl Plugin for ConfigPlugin {
    type Deps = ();

    fn name(&self) -> &str {
        "config"
    }

    async fn apply(&self, ctx: &Ctx, _: ()) -> Result {
        let cwd = self
            .cwd
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let loaded = match self.env.clone() {
            Some(env) => load_app_config_detailed_with(
                self.config_path.as_deref(),
                move |k| env(k),
                Some(&cwd),
                &self.sections,
            )?,
            None => load_app_config_detailed(self.config_path.as_deref(), &self.sections)?,
        };
        let home = self
            .env
            .as_ref()
            .and_then(|env| env("HOME"))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let agent_dir = home.join(".xylitol");
        ctx.provide(ConfigService {
            app: loaded.config,
            agent_dir,
            cwd,
            from_yaml_layers: loaded.from_yaml_layers,
            external_config_keys: std::sync::Mutex::new(Vec::new()),
        })?;
        Ok(())
    }
}
