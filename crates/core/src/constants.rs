pub const AUTOMATION_FILE_EXTENSION: &str = ".automation.yml";
pub const PROCEDURE_FILE_EXTENSION: &str = ".procedure.yml";
pub const WORKFLOW_SAVED_FROM_QUERY_DIR: &str = "workflows/saved";
pub const AUTOMATION_SAVED_DIR: &str = "automations/saved";
pub const PROCEDURE_SAVED_DIR: &str = "procedures/saved";
pub const OXY_ENCRYPTION_KEY_VAR: &str = "OXY_ENCRYPTION_KEY";
// The Slack app's environment variable names moved to the kernel in depth G2b
// (wave G), so `oxy-slack` reads them without `oxy`; re-exported here.
pub use oxy_shared::slack_env::*;
