pub use xylitol_protocol::product_commands::ProductSlashCommand;

pub fn product_slash_commands() -> Vec<ProductSlashCommand> {
    let mut commands = xylitol_protocol::product_commands::product_slash_commands();
    commands.extend([
        ProductSlashCommand {
            name: "stage-name",
            description: "Show, set, or refresh the session stage name",
            argument_hint: Some("[name|refresh]"),
        },
        ProductSlashCommand {
            name: "fold",
            description: "Show or change activity display level",
            argument_hint: Some(
                "[quiet|summary|recent|full|reset|thinking|tools|args|output|diff]",
            ),
        },
        ProductSlashCommand {
            name: "perf",
            description: "Show last render performance snapshot",
            argument_hint: None,
        },
        ProductSlashCommand {
            name: "capabilities",
            description: "Toggle session tools and MCP servers",
            argument_hint: None,
        },
        ProductSlashCommand {
            name: "retry",
            description: "Retry the last user prompt",
            argument_hint: None,
        },
    ]);
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_catalog_primary_names() {
        let names: Vec<&str> = product_slash_commands().iter().map(|c| c.name).collect();
        assert!(names.contains(&"session-tree"));
        assert!(names.contains(&"model"));
        assert!(names.contains(&"exit"));
    }
}
