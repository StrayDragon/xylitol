pub use xylitol_protocol::product_commands::{ProductSlashCommand, product_slash_commands};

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
