use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::SessionTreeKind;

#[derive(Debug, Clone, Serialize, Deserialize, strum::VariantNames, strum::IntoStaticStr)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Prompt {
        message: String,
        #[serde(default)]
        contexts: Vec<Value>,
    },
    Abort {},
    GetState {},
    SetModel {
        #[serde(default)]
        provider: String,
        model_id: String,
    },
    CycleModel {},
    GetAvailableModels {},
    SetThinkingLevel {
        level: String,
    },
    Bash {
        command: String,
        #[serde(default)]
        exclude_from_context: bool,
    },
    Compact {
        #[serde(default)]
        instructions: Option<String>,
    },
    GetSessionStats {},
    ExportHtml {
        #[serde(default)]
        output_path: Option<String>,
    },
    ExportJsonl {
        #[serde(default)]
        output_path: Option<String>,
    },
    ImportJsonl {
        input_path: String,
    },
    SwitchSession {
        session_path: String,
    },
    Fork {
        entry_id: String,
        #[serde(default)]
        position: Option<String>,
    },
    GetMessages {
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        before_entry_id: Option<String>,
    },
    #[serde(rename = "estimate_context")]
    EstimateContext {},
    GetCommands {},
    PluginCommand {
        plugin: String,
        args: String,
    },
    GetCapabilities {},
    SetCapability {
        id: String,
        enabled: bool,
    },
    ClearCapabilities {},
    SessionTree {
        #[serde(default = "default_session_tree_kind")]
        kind: SessionTreeKind,
    },
    TravelSessionTree {
        kind: SessionTreeKind,
        entry_id: String,
    },
    AppendEntryLabel {
        target_id: String,
        #[serde(default)]
        label: Option<String>,
    },
    ListSessions {},
    LoadSessionEntries {
        session_id: String,
    },
    NewSession {},
    GetSessionName {},
    SetSessionName {
        name: String,
    },
    SetSessionNameFor {
        session_id: String,
        name: String,
    },
    GenerateSessionName {
        #[serde(default)]
        force: bool,
    },
    DeleteSession {
        session_id: String,
    },
    SessionDetach {
        session_id: String,
    },
    Reload {},
    LoadedResources {},
    McpCatalog {},
    McpResourceRead {
        server: String,
        uri: String,
    },
    McpPromptGet {
        server: String,
        name: String,
        #[serde(default)]
        arguments: Value,
    },
    #[serde(rename = "mcp_oauth_start")]
    McpOAuthStart {
        server: String,
    },
    #[serde(rename = "mcp_oauth_cancel")]
    McpOAuthCancel {
        flow_id: String,
    },
    #[serde(rename = "mcp_oauth_status")]
    McpOAuthStatus {
        flow_id: String,
    },
    #[serde(rename = "queue_stats")]
    GetQueueStats {},
    RevokeQueueItem {
        id: String,
    },
    Steer {
        message: String,
    },
    FollowUp {
        message: String,
    },
    ClearQueue {
        #[serde(default = "default_true")]
        clear_steer: bool,
        #[serde(default = "default_true")]
        clear_follow_up: bool,
    },
    Subscribe {
        session_id: String,
        last_seq: u64,
        #[serde(default)]
        workspaces: Vec<String>,
    },
    SetWorkspaces {
        workspaces: Vec<String>,
    },
    ConfigWorkspaces {
        #[serde(default)]
        workspaces: Option<Vec<String>>,
    },
    AnswerQuestion {
        call_id: String,
        answer: String,
    },
    Quit {},
}

fn default_true() -> bool {
    true
}

fn default_session_tree_kind() -> SessionTreeKind {
    SessionTreeKind::MessageHistory
}
