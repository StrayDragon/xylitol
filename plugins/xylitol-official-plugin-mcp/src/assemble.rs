use std::sync::Arc;

use serde_json::Value;

use super::adapter::{McpPromptAdapter, McpResourceAdapter, McpToolAdapter};
use super::client::McpClientManager;
use super::config::McpServerConfig;
use xylitol_plugin_sdk::XyTool;

pub fn mcp_enabled(servers: &Option<Vec<McpServerConfig>>) -> bool {
    servers.as_ref().is_some_and(|s| !s.is_empty())
}

pub fn adapters_from_discovered(
    manager: Arc<McpClientManager>,
    rows: &[(String, String, String, Value)],
) -> Vec<Arc<dyn XyTool>> {
    rows.iter()
        .map(|(server_id, tool_name, description, schema)| {
            Arc::new(McpToolAdapter::new(
                server_id.clone(),
                tool_name.clone(),
                description.clone(),
                Some(schema.clone()),
                manager.clone(),
            )) as Arc<dyn XyTool>
        })
        .collect()
}

pub fn prompt_adapters_from_discovered(
    manager: Arc<McpClientManager>,
    rows: &[(String, String, String, Value)],
) -> Vec<Arc<dyn XyTool>> {
    rows.iter()
        .map(|(server_id, prompt_name, description, schema)| {
            Arc::new(McpPromptAdapter::new(
                server_id.clone(),
                prompt_name.clone(),
                description.clone(),
                Some(schema.clone()),
                manager.clone(),
            )) as Arc<dyn XyTool>
        })
        .collect()
}

pub fn resource_adapters_from_discovered(
    manager: Arc<McpClientManager>,
    rows: &[(String, String, String, String)],
) -> Vec<Arc<dyn XyTool>> {
    rows.iter()
        .map(|(server_id, _uri, name, description)| {
            let description = if description.is_empty() {
                format!("Read MCP resource {name} from {server_id}")
            } else {
                format!("{description} (resource {name} from {server_id})")
            };
            Arc::new(McpResourceAdapter::new(
                server_id.clone(),
                description,
                manager.clone(),
            )) as Arc<dyn XyTool>
        })
        .collect()
}

pub async fn connect_and_discover(
    servers: &[McpServerConfig],
) -> Option<(Arc<McpClientManager>, Vec<Arc<dyn XyTool>>)> {
    connect_and_discover_at(servers, None, None).await
}

pub async fn connect_and_discover_at(
    servers: &[McpServerConfig],
    workspace: Option<&std::path::Path>,
    progress: Option<super::client::McpConnectTarget>,
) -> Option<(Arc<McpClientManager>, Vec<Arc<dyn XyTool>>)> {
    if servers.is_empty() {
        return None;
    }

    let manager = Arc::new(McpClientManager::new());
    manager
        .connect_servers_with_progress(servers, workspace, progress.clone())
        .await;
    let rows = manager.list_all_tools().await;
    let mut tools = adapters_from_discovered(manager.clone(), &rows);
    let prompts = manager.list_all_prompts().await;
    tools.extend(prompt_adapters_from_discovered(manager.clone(), &prompts));
    let resources = manager.list_all_resources().await;
    tools.extend(resource_adapters_from_discovered(
        manager.clone(),
        &resources,
    ));
    if let Some((progress, generation)) = progress.as_ref() {
        let mut snap = progress.lock().await;
        if snap.generation == *generation {
            snap.connecting = false;
            snap.current = None;
        }
    }
    Some((manager, tools))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_enabled_none_and_empty() {
        assert!(!mcp_enabled(&None));
        assert!(!mcp_enabled(&Some(vec![])));
    }

    #[test]
    fn mcp_enabled_nonempty() {
        let servers = Some(vec![McpServerConfig {
            name: "fs".into(),
            ..Default::default()
        }]);
        assert!(mcp_enabled(&servers));
    }

    #[test]
    fn adapters_from_discovered_names() {
        let manager = Arc::new(McpClientManager::new());
        let rows = vec![(
            "fs".into(),
            "read".into(),
            "Read a file".into(),
            serde_json::json!({"type": "object"}),
        )];
        let tools = adapters_from_discovered(manager, &rows);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name(), "mcp__fs__read");
    }

    #[tokio::test]
    async fn connect_and_discover_empty_is_none() {
        let result = connect_and_discover(&[]).await;
        assert!(result.is_none());
    }

    #[test]
    fn validate_stdio_requires_command() {
        let cfg = McpServerConfig {
            name: "x".into(),
            transport: crate::McpTransportKind::Stdio,
            command: None,
            ..Default::default()
        };
        assert!(cfg.validate().unwrap_err().to_string().contains("command"));
    }

    #[tokio::test]
    async fn connect_and_discover_invalid_still_returns_manager() {
        let servers = [McpServerConfig {
            name: "bad".into(),
            transport: crate::McpTransportKind::Stdio,
            command: None,
            ..Default::default()
        }];
        let result = connect_and_discover(&servers).await;
        let Some((manager, tools)) = result else {
            panic!("non-empty server list should still construct manager");
        };
        assert!(tools.is_empty());
        let diags = manager.diagnostics().await;
        assert!(!diags.is_empty());
        assert!(manager.connected_servers().await.is_empty());
    }

    fn fixture_server_script() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/mcp_fixture_server.py")
    }

    fn fixture_mcp_config(name: &str, tools: &str) -> McpServerConfig {
        let mut env = std::collections::HashMap::new();
        env.insert("XYLITOL_MCP_FIXTURE_TOOLS".into(), tools.into());
        McpServerConfig {
            name: name.into(),
            transport: crate::McpTransportKind::Stdio,
            // ~keep 经 uv run 统一解释器，与 justfile 的 XYLITOL_PY 同源。
            command: Some("uv".into()),
            args: Some(vec![
                "run".into(),
                "python".into(),
                fixture_server_script().display().to_string(),
            ]),
            env: Some(env),
            ..Default::default()
        }
    }

    struct AcceptNameGateway;

    struct DeclineGateway;

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::mcp::McpElicitationGateway for DeclineGateway {
        async fn elicit(
            &self,
            _request: xylitol_plugin_sdk::mcp::McpElicitationRequest,
        ) -> xylitol_plugin_sdk::mcp::McpElicitationResponse {
            xylitol_plugin_sdk::mcp::McpElicitationResponse {
                action: xylitol_plugin_sdk::mcp::McpElicitationAction::Decline,
                content: None,
            }
        }
    }

    #[async_trait::async_trait]
    impl xylitol_plugin_sdk::mcp::McpElicitationGateway for AcceptNameGateway {
        async fn elicit(
            &self,
            request: xylitol_plugin_sdk::mcp::McpElicitationRequest,
        ) -> xylitol_plugin_sdk::mcp::McpElicitationResponse {
            assert!(request.schema["properties"]["name"].is_object());
            xylitol_plugin_sdk::mcp::McpElicitationResponse {
                action: xylitol_plugin_sdk::mcp::McpElicitationAction::Accept,
                content: Some(serde_json::json!({"name": "Ada"})),
            }
        }
    }

    #[tokio::test]
    async fn fixture_elicitation_accept_round_trip() {
        let script = fixture_server_script();
        assert!(
            script.is_file(),
            "missing fixture server at {}",
            script.display()
        );
        xylitol_plugin_sdk::mcp::set_mcp_elicitation_gateway(std::sync::Arc::new(
            AcceptNameGateway,
        ));
        let (manager, _tools) =
            connect_and_discover(&[fixture_mcp_config("fixture", "elicit_name")])
                .await
                .expect("discover fixture");
        let result = manager
            .call_tool("fixture", "elicit_name", serde_json::json!({}))
            .await
            .expect("elicit_name");
        let text = result.to_string();
        assert!(
            text.contains("Ada"),
            "MRTR accept must return user content; got {text}"
        );

        xylitol_plugin_sdk::mcp::set_mcp_elicitation_gateway(std::sync::Arc::new(DeclineGateway));
        let declined = manager
            .call_tool("fixture", "elicit_name", serde_json::json!({}))
            .await
            .expect("elicit_name decline");
        assert!(
            declined.to_string().contains("declined"),
            "MRTR decline must return decline result; got {declined}"
        );
    }

    #[tokio::test]
    async fn connect_and_discover_fixture_exposes_ping_tool() {
        let script = fixture_server_script();
        assert!(
            script.is_file(),
            "missing fixture server at {}",
            script.display()
        );
        let (manager, tools) = connect_and_discover(&[fixture_mcp_config("fixture", "ping")])
            .await
            .expect("discover");
        let names: Vec<_> = tools.iter().map(|t| t.name().to_string()).collect();
        assert!(
            names.iter().any(|n| n == "mcp__fixture__ping"),
            "expected mcp__fixture__ping, got {names:?}; diags={:?}",
            manager.diagnostics().await
        );
        assert!(
            manager
                .connected_servers()
                .await
                .iter()
                .any(|s| s.id == "fixture"),
            "fixture MUST show as connected"
        );
        let ping = tools
            .iter()
            .find(|t| t.name() == "mcp__fixture__ping")
            .expect("ping tool");
        let out = ping
            .execute(
                &xylitol_plugin_sdk::XyToolCtx::new("call-1"),
                serde_json::json!({}),
            )
            .await
            .expect("ping execute");
        assert!(
            out.contains("pong"),
            "real MCP call MUST return fixture pong: {out}"
        );
        manager.shutdown().await;
    }

    #[tokio::test]
    async fn connect_and_discover_fixture_can_add_echo_tool() {
        let (manager, tools) = connect_and_discover(&[fixture_mcp_config("fixture", "ping,echo")])
            .await
            .expect("discover");
        let names: Vec<_> = tools.iter().map(|t| t.name().to_string()).collect();
        assert!(names.iter().any(|n| n == "mcp__fixture__ping"), "{names:?}");
        assert!(names.iter().any(|n| n == "mcp__fixture__echo"), "{names:?}");
        manager.shutdown().await;
    }
}
