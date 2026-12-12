//! The names of the environment variables the Slack app is configured by
//! (`oxy_slack::config::SlackConfig` reads them). Moved here from
//! `oxy_config_loader::constants` in depth G2b (wave G) so `oxy-slack` names them without
//! depending on `oxy`; `oxy_config_loader::constants` re-exports them. Names only: the read
//! itself stays in `oxy-slack`.

pub const OXY_SLACK_CLIENT_ID_VAR: &str = "OXY_SLACK_CLIENT_ID";
pub const OXY_SLACK_CLIENT_SECRET_VAR: &str = "OXY_SLACK_CLIENT_SECRET";
pub const OXY_SLACK_SIGNING_SECRET_VAR: &str = "OXY_SLACK_SIGNING_SECRET";
pub const OXY_SLACK_APP_BASE_URL_VAR: &str = "OXY_SLACK_APP_BASE_URL";
pub const OXY_SLACK_ENABLED_VAR: &str = "OXY_SLACK_ENABLED";
pub const OXY_SLACK_APP_LEVEL_TOKEN_VAR: &str = "OXY_SLACK_APP_LEVEL_TOKEN";
pub const OXY_SLACK_CHART_UPLOAD_VAR: &str = "OXY_SLACK_CHART_UPLOAD";
