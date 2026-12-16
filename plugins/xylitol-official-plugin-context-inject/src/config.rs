use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use xylitol_plugin_sdk::config_section::SectionBinding;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ContextInjectConfig {
    pub global: Vec<InjectorConfig>,
    pub project: Vec<InjectorConfig>,
    pub user: Vec<InjectorConfig>,
    #[serde(default)]
    pub workspace_context_tools: Vec<String>,
}

impl ContextInjectConfig {
    pub fn validate(&self) -> Result<(), String> {
        for tier in [&self.global, &self.project, &self.user] {
            let mut ids = std::collections::HashSet::new();
            for injector in tier {
                if injector.id.trim().is_empty() {
                    return Err("context_inject injector id must not be empty".into());
                }
                if !ids.insert(injector.id.clone()) {
                    return Err(format!(
                        "duplicate context_inject injector id: {}",
                        injector.id
                    ));
                }
                if injector.command.trim().is_empty() {
                    return Err(format!(
                        "context_inject injector {} command must not be empty",
                        injector.id
                    ));
                }
            }
        }
        Ok(())
    }

    // @llmanspec:req:r3311#注入器三层覆盖推进
    pub fn merged(&self) -> Vec<InjectorConfig> {
        let mut merged: Vec<InjectorConfig> = Vec::new();
        for tier in [&self.global, &self.project, &self.user] {
            for injector in tier {
                match merged
                    .iter()
                    .position(|existing| existing.id == injector.id)
                {
                    Some(index) => merged[index] = injector.clone(),
                    None => merged.push(injector.clone()),
                }
            }
        }
        merged
    }

    pub fn is_active(&self) -> bool {
        !self.global.is_empty() || !self.project.is_empty() || !self.user.is_empty()
    }

    pub fn workspace_context_tools(&self) -> Vec<String> {
        if self.workspace_context_tools.is_empty() {
            ["read", "write", "edit"]
                .iter()
                .map(|tool| (*tool).to_string())
                .collect()
        } else {
            self.workspace_context_tools.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "ContextInjectorConfig")]
pub struct InjectorConfig {
    pub id: String,
    pub point: InjectorPoint,
    pub command: String,
    #[serde(default)]
    pub placement: Placement,
    #[serde(default)]
    pub dedup: DedupMode,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ContextInjectPoint")]
pub enum InjectorPoint {
    SessionStart,
    SessionShutdown,
    TurnStart,
    TurnEnd,
    TurnPre,
    StepStart,
    StepEnd,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ContextInjectPlacement")]
pub enum Placement {
    #[default]
    HistoryRow,
    Ephemeral,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "ContextInjectDedup")]
pub enum DedupMode {
    #[default]
    None,
    LatestWins,
    SuppressIfUnchanged,
}

impl SectionBinding for ContextInjectConfig {
    const KEY: &'static str = "context_inject";

    fn schema_value() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(ContextInjectConfig))
            .expect("context_inject schema")
    }

    fn default_value() -> serde_json::Value {
        serde_json::to_value(ContextInjectConfig::default()).expect("context_inject default")
    }
}

pub fn config_section() -> xylitol_plugin_sdk::config_section::ConfigSection {
    <ContextInjectConfig as SectionBinding>::descriptor()
}

#[cfg(test)]
mod section_decl_tests {
    use super::*;

    #[test]
    fn context_inject_section_declares_key_schema_default() {
        assert_eq!(
            <ContextInjectConfig as SectionBinding>::KEY,
            "context_inject"
        );
        let section = config_section();
        assert_eq!(section.key, <ContextInjectConfig as SectionBinding>::KEY);
        assert!((section.schema)().is_object());
        assert_eq!(
            (section.default)(),
            serde_json::to_value(ContextInjectConfig::default()).expect("context_inject default")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_ids_are_rejected() {
        let config = ContextInjectConfig {
            global: vec![
                InjectorConfig {
                    id: "a".into(),
                    point: InjectorPoint::TurnPre,
                    command: "true".into(),
                    placement: Placement::Ephemeral,
                    dedup: DedupMode::None,
                    timeout_secs: None,
                    group: None,
                },
                InjectorConfig {
                    id: "a".into(),
                    point: InjectorPoint::StepStart,
                    command: "true".into(),
                    placement: Placement::Ephemeral,
                    dedup: DedupMode::None,
                    timeout_secs: None,
                    group: None,
                },
            ],
            project: Vec::new(),
            user: Vec::new(),
            workspace_context_tools: Vec::new(),
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn empty_command_is_rejected() {
        let config = ContextInjectConfig {
            global: vec![InjectorConfig {
                id: "a".into(),
                point: InjectorPoint::TurnPre,
                command: "  ".into(),
                placement: Placement::Ephemeral,
                dedup: DedupMode::None,
                timeout_secs: None,
                group: None,
            }],
            project: Vec::new(),
            user: Vec::new(),
            workspace_context_tools: Vec::new(),
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn valid_config_passes() {
        let config = ContextInjectConfig {
            user: vec![InjectorConfig {
                id: "git-status".into(),
                point: InjectorPoint::TurnPre,
                command: "git status --short".into(),
                placement: Placement::Ephemeral,
                dedup: DedupMode::SuppressIfUnchanged,
                timeout_secs: Some(2),
                group: None,
            }],
            global: Vec::new(),
            project: Vec::new(),
            workspace_context_tools: Vec::new(),
        };
        assert!(config.validate().is_ok());
        assert!(config.is_active());
    }

    #[test]
    fn workspace_context_tools_defaults_and_accepts_custom() {
        let config = ContextInjectConfig::default();
        assert_eq!(config.workspace_context_tools(), ["read", "write", "edit"]);
        let config = ContextInjectConfig {
            workspace_context_tools: vec!["grep".into(), "bash".into()],
            ..Default::default()
        };
        assert_eq!(config.workspace_context_tools(), ["grep", "bash"]);
    }
}
