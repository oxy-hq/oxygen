//! The reader's process-lifetime loop: poll, handle, and once an hour sweep
//! held mail, receipts and the log past their age. Stops on shutdown.

use std::time::Duration;

use chrono::{DateTime, Utc};
use oxy_custom_apps::storage::held_mail::SweepPass;
use oxy_custom_apps::storage::{held_mail, mail_log, mail_receipts};
use oxy_shared::custom_apps_planes::storage::StorageError;
use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

use super::super::metrics;
use super::reader::MailReader;

/// How long to wait after a failed poll, so a broken queue is not hammered.
const ERROR_BACKOFF: Duration = Duration::from_secs(5);

/// Each sweep runs at most this often.
const SWEEP_EVERY: chrono::Duration = chrono::Duration::hours(1);

/// When a sweep last ran, and where its listing stopped.
#[derive(Debug, Default)]
pub(super) struct Sweeper {
    last: Option<DateTime<Utc>>,
    resume: Option<String>,
}

impl Sweeper {
    /// Whether a pass is due at `now`: never run, or a full interval ago. A
    /// pass that stopped part way (its page bound) is due again at once.
    pub(super) fn due(&self, now: DateTime<Utc>) -> bool {
        self.resume.is_some() || self.last.is_none_or(|last| now - last >= SWEEP_EVERY)
    }

    /// Take in what a pass at `now` came to; `what` names it in the log.
    fn finished(&mut self, now: DateTime<Utc>, what: &str, pass: Result<SweepPass, StorageError>) {
        match pass {
            Ok(done) => {
                if done.next.is_none() {
                    self.last = Some(now);
                }
                self.resume = done.next;
                if done.deleted > 0 {
                    tracing::info!(
                        deleted = done.deleted,
                        what,
                        "mail in: expired mail deleted"
                    );
                }
            }
            Err(e) => {
                // Try the whole listing again an interval from now.
                self.last = Some(now);
                tracing::warn!(error = %e, what, "mail in: a sweep failed; will retry");
            }
        }
    }
}

/// What is swept, each at its own pace.
#[derive(Debug, Default)]
struct Sweepers {
    held: Sweeper,
    receipts: Sweeper,
    log: Sweeper,
}

impl Sweepers {
    async fn pass(&mut self, now: DateTime<Utc>) {
        if self.held.due(now) {
            let pass = held_mail::sweep_expired(now, self.held.resume.take()).await;
            self.held.finished(now, "held", pass);
        }
        if self.receipts.due(now) {
            let pass = mail_receipts::sweep_expired(now, self.receipts.resume.take()).await;
            self.receipts.finished(now, "receipts", pass);
        }
        if self.log.due(now) {
            let pass = mail_log::sweep_expired(now, self.log.resume.take()).await;
            self.log.finished(now, "log", pass);
        }
    }
}

/// Run until `shutdown`. A failed poll is logged and retried.
pub async fn run(db: DatabaseConnection, reader: MailReader, shutdown: CancellationToken) {
    let mut sweepers = Sweepers::default();
    loop {
        let polled = tokio::select! {
            _ = shutdown.cancelled() => return,
            polled = reader.receive() => polled,
        };
        match polled {
            Ok(batch) if !batch.is_empty() => {
                let report = reader.handle_batch(&db, &batch).await;
                tracing::info!(
                    received = batch.len(),
                    deleted = report.deleted,
                    kept = report.kept,
                    "mail in: batch handled"
                );
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "mail in: the queue could not be read; retrying");
                metrics::reader("poll_failed");
                tokio::select! {
                    _ = shutdown.cancelled() => return,
                    _ = tokio::time::sleep(ERROR_BACKOFF) => {}
                }
            }
        }
        sweepers.pass(Utc::now()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hours: i64) -> DateTime<Utc> {
        "2026-12-22T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + chrono::Duration::hours(hours)
    }

    #[test]
    fn the_sweep_runs_at_most_once_an_hour() {
        let mut sweeper = Sweeper::default();
        assert!(sweeper.due(at(0)), "a first pass runs at once");
        sweeper.last = Some(at(0));
        assert!(!sweeper.due(at(0) + chrono::Duration::minutes(59)));
        assert!(sweeper.due(at(1)));
    }

    #[test]
    fn a_pass_that_stopped_part_way_resumes_without_waiting() {
        let sweeper = Sweeper {
            last: Some(at(0)),
            resume: Some("cursor".into()),
        };
        assert!(sweeper.due(at(0)));
    }
}
