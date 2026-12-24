//! The agent file's `validation:` section. No engine runs these rules any
//! more; the shape stays so a file that has them still parses, and a run lists
//! `validation` among the keys it ignores.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Validation section of the agent YAML config. Ignored.
#[derive(Debug, Clone, Serialize, Deserialize, Default, JsonSchema)]
pub struct ValidationConfig {
    #[serde(default)]
    pub rules: RuleSetConfig,
}

/// Rules grouped by the stage they applied to.
#[derive(Debug, Clone, Serialize, Deserialize, Default, JsonSchema)]
pub struct RuleSetConfig {
    #[serde(default)]
    pub specified: Vec<RuleEntry>,
    #[serde(default)]
    pub solvable: Vec<RuleEntry>,
    #[serde(default)]
    pub solved: Vec<RuleEntry>,
}

/// One entry in a rule list; its other keys are the rule's own parameters.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RuleEntry {
    pub name: String,
    #[serde(default = "bool_true")]
    pub enabled: bool,
    #[serde(flatten, default)]
    pub params: serde_json::Value,
}

fn bool_true() -> bool {
    true
}
