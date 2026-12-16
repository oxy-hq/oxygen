//! The ops Slack channel: where the platform posts what an Oxy operator should
//! read, as the deployment set it.
//!
//! * `OXY_OPS_SLACK_BOT_TOKEN` and `OXY_OPS_SLACK_CHANNEL`: the bot and the
//!   channel Workspace Health pages with. Both or nothing is posted. Workspace
//!   Health and the custom-app failure page still read them at their call sites
//!   (`crates/tooling/guards/tests/integration/env_reads/allowed.rs`); new
//!   readers take them from here.
//! * `OXY_OPS_SLACK_DB_REPORT_CHANNEL`: where the weekly control-plane Postgres
//!   statement report goes (`oxy_platform::db::statement_report`), when not to
//!   the paging channel.
//!
//! Blank is unset. Permissive: nothing here refuses a boot; with no target the
//! report is in the logs only.

/// The ops Slack settings. The token is a credential, so it is never printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OpsSlackConfig {
    /// `OXY_OPS_SLACK_BOT_TOKEN`.
    pub bot_token: Option<String>,
    /// `OXY_OPS_SLACK_CHANNEL`.
    pub channel: Option<String>,
    /// `OXY_OPS_SLACK_DB_REPORT_CHANNEL`.
    pub db_report_channel: Option<String>,
}

impl std::fmt::Debug for OpsSlackConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpsSlackConfig")
            .field("bot_token", &self.bot_token.as_ref().map(|_| "(not shown)"))
            .field("channel", &self.channel)
            .field("db_report_channel", &self.db_report_channel)
            .finish()
    }
}

/// Where a post goes: the bot token and the channel.
#[derive(Clone, PartialEq, Eq)]
pub struct OpsSlackTarget {
    pub bot_token: String,
    pub channel: String,
}

impl std::fmt::Debug for OpsSlackTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpsSlackTarget")
            .field("bot_token", &"(not shown)")
            .field("channel", &self.channel)
            .finish()
    }
}

impl OpsSlackConfig {
    /// Parse from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| {
            var(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self {
            bot_token: set("OXY_OPS_SLACK_BOT_TOKEN"),
            channel: set("OXY_OPS_SLACK_CHANNEL"),
            db_report_channel: set("OXY_OPS_SLACK_DB_REPORT_CHANNEL"),
        }
    }

    /// Where the weekly statement report is posted: its own channel when set,
    /// else the ops channel. `None` without a token or any channel.
    pub fn db_report_target(&self) -> Option<OpsSlackTarget> {
        let channel = self.db_report_channel.as_ref().or(self.channel.as_ref())?;
        Some(OpsSlackTarget {
            bot_token: self.bot_token.clone()?,
            channel: channel.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> OpsSlackConfig {
        OpsSlackConfig::parse(&|name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn the_report_goes_to_its_own_channel_else_the_ops_channel() {
        let both = parse(&[
            ("OXY_OPS_SLACK_BOT_TOKEN", "xoxb-1"),
            ("OXY_OPS_SLACK_CHANNEL", "C_OPS"),
            ("OXY_OPS_SLACK_DB_REPORT_CHANNEL", " C_DB "),
        ]);
        let target = both.db_report_target().expect("a target");
        assert_eq!(target.channel, "C_DB");
        assert_eq!(target.bot_token, "xoxb-1");

        let ops_only = parse(&[
            ("OXY_OPS_SLACK_BOT_TOKEN", "xoxb-1"),
            ("OXY_OPS_SLACK_CHANNEL", "C_OPS"),
            ("OXY_OPS_SLACK_DB_REPORT_CHANNEL", "  "),
        ]);
        assert_eq!(ops_only.db_report_target().unwrap().channel, "C_OPS");
    }

    #[test]
    fn no_token_or_no_channel_is_no_target() {
        assert_eq!(parse(&[]).db_report_target(), None);
        assert_eq!(
            parse(&[("OXY_OPS_SLACK_CHANNEL", "C_OPS")]).db_report_target(),
            None
        );
        assert_eq!(
            parse(&[("OXY_OPS_SLACK_BOT_TOKEN", "xoxb-1")]).db_report_target(),
            None
        );
    }

    #[test]
    fn the_token_is_never_printed() {
        let cfg = parse(&[
            ("OXY_OPS_SLACK_BOT_TOKEN", "xoxb-secret"),
            ("OXY_OPS_SLACK_CHANNEL", "C_OPS"),
        ]);
        let printed = format!("{cfg:?} {:?}", cfg.db_report_target().unwrap());
        assert!(!printed.contains("xoxb-secret"), "{printed}");
        assert!(printed.contains("C_OPS"), "{printed}");
    }
}
