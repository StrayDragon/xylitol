use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionTreeKind {
    MessageHistory,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kind_is_rejected_by_serde() {
        assert!(serde_json::from_str::<SessionTreeKind>("\"message_history\"").is_ok());
        assert!(serde_json::from_str::<SessionTreeKind>("\"file_browser\"").is_err());
    }
}
