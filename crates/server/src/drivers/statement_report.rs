//! The weekly control-plane Postgres statement report (review gap G12): once
//! a week across the fleet, read the top statements by total and by mean time
//! from `pg_stat_statements` (`oxy_platform::db::statement_report`), log them,
//! and post them to the ops Slack channel.
//!
//! **Why a fleet job, not a `TaskSpec`.** The queue is per workspace, and this
//! report belongs to none, like the audit anchor beside it. What a task would
//! give it is here by other means: the week is claimed in `fleet_job_claims`
//! by the database's clock, so however many workers start the job one of them
//! reports, and a restart neither repeats nor resets the week. A replica that
//! dies mid-pass loses that week's report; the next week's covers it, since the
//! numbers are cumulative.
//!
//! **Where it goes.** Every listed statement is a structured log line on
//! target `db_statement_report`, always. With an ops Slack bot and channel
//! (`OXY_OPS_SLACK_BOT_TOKEN` and `OXY_OPS_SLACK_DB_REPORT_CHANNEL`, else
//! `OXY_OPS_SLACK_CHANNEL`) the report is also posted there, which is what
//! makes someone read it. A deployment without a readable
//! `pg_stat_statements` logs one notice a week saying why.

use std::time::Duration;

use oxy_platform::db::statement_report::{self, ReadOutcome};
use oxy_slack_client::{SlackClient, SlackPost};
use oxy_surface_core::config::ops_slack::OpsSlackTarget;
use sea_orm::DatabaseConnection;

/// The job's row in `fleet_job_claims`.
pub(super) const JOB: &str = "db_statement_report";

/// Once a week across the fleet.
const INTERVAL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// How long the Slack post may take, retries included.
const POST_TIMEOUT: Duration = Duration::from_secs(30);

/// Start the weekly loop. Every process that runs singleton work starts it;
/// the claim makes it one report a week. A fresh deployment reports at the
/// first poll, so the first report follows the deploy that ships this.
pub(super) fn spawn(db: DatabaseConnection, shutdown: tokio_util::sync::CancellationToken) {
    let slack = oxy_surface_core::config::BootConfig::current()
        .ops_slack
        .db_report_target();
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        JOB,
        INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let (db, slack) = (pass_db.clone(), slack.clone());
            async move { pass(&db, slack.as_ref()).await }
        },
    ));
}

/// One report: read, log, post.
async fn pass(db: &DatabaseConnection, slack: Option<&OpsSlackTarget>) {
    let report = match statement_report::read(db, statement_report::TOP_N).await {
        Ok(ReadOutcome::Report(report)) => report,
        Ok(ReadOutcome::Unavailable(why)) => {
            tracing::info!(
                target: "db_statement_report",
                reason = why,
                "control-plane Postgres: no statement report this week; pg_stat_statements is not readable here"
            );
            return;
        }
        Err(e) => {
            tracing::warn!(
                target: "db_statement_report",
                error = %e,
                "control-plane Postgres: the statement report's read failed; next week's tries again"
            );
            return;
        }
    };
    statement_report::log(&report);
    let Some(target) = slack else {
        tracing::info!(
            target: "db_statement_report",
            "control-plane Postgres: no ops Slack channel is configured; the statement report is in the logs only"
        );
        return;
    };
    let text = statement_report::render(&report);
    let post = SlackPost::new(&target.channel, &text);
    if let Err(e) = SlackClient::new()
        .send_within(&target.bot_token, &post, POST_TIMEOUT)
        .await
    {
        tracing::warn!(
            target: "db_statement_report",
            error = %e,
            "control-plane Postgres: the statement report was not posted to Slack; it is in the logs"
        );
    }
}
