//! [`ThinkingMode`], a run's thinking preset. Out of `agentic_pipeline`
//! (depth agentic-4, A2), re-exported there at its old path.

use serde::{Deserialize, Serialize};

/// Thinking mode preset for a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum ThinkingMode {
    #[default]
    Auto,
    ExtendedThinking,
}

impl ThinkingMode {
    /// Serialize for DB storage. Always returns `Some` so analytics queries can
    /// filter on `thinking_mode` without special-casing NULL. NULL in the
    /// column means "mode was never set" (e.g. legacy rows), not "Auto".
    pub fn to_db(self) -> Option<String> {
        match self {
            Self::Auto => Some("auto".to_string()),
            Self::ExtendedThinking => Some("extended_thinking".to_string()),
        }
    }

    pub fn is_extended(self) -> bool {
        matches!(self, Self::ExtendedThinking)
    }
}
