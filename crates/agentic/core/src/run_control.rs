//! The `RunControl` port (domain R7): how a domain stops a run of its own
//! without depending on the runtime that drives it.
//!
//! The workspace-preview ceiling (`oxy-previews`) asks an overdue run to stop
//! and then retires it. Both writes are the runtime's
//! (`agentic_runtime::crud::{request_cancel, retire_run}`), so a domain that
//! called them directly held a domain → infra edge. It now names this trait,
//! and `agentic_runtime::run_control::DurableRunControl` implements it.
//!
//! Generic over the caller's connection `Db`, like
//! [`crate::run_queue::RunQueue`], so this crate names no database library.
//! Each call is one statement on its own, so it takes a connection, not a
//! transaction: a cancel request recorded before a failed retire still stands.

/// Why a run could not be stopped. The adapter's own error (a `sea_orm::DbErr`
/// today) is the source, so a caller that cares can downcast it.
#[derive(Debug, thiserror::Error)]
#[error("could not stop run {run_id}: {source}")]
pub struct RunControlError {
    pub run_id: String,
    #[source]
    pub source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

/// Stop a domain's run, through the caller's connection `Db`.
///
/// Implemented once, in `agentic-runtime`, and handed to the domain by the
/// composition root as a required value.
#[async_trait::async_trait]
pub trait RunControl<Db: Sync>: Send + Sync {
    /// Ask whoever drives `run_id` to stop. A live driver notices and winds
    /// down; a run nothing drives is unchanged until [`Self::retire`].
    async fn request_cancel(&self, db: &Db, run_id: &str) -> Result<(), RunControlError>;

    /// Make `run_id` and its task tree terminal (failed, with `reason`)
    /// whether or not anything is driving it, and cancel its queued tasks, all
    /// in one transaction.
    async fn retire(&self, db: &Db, run_id: &str, reason: &str) -> Result<(), RunControlError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A connection stand-in: what was written through it.
    #[derive(Default)]
    struct FakeDb(Mutex<Vec<String>>);

    struct Recording;

    #[async_trait::async_trait]
    impl RunControl<FakeDb> for Recording {
        async fn request_cancel(&self, db: &FakeDb, run_id: &str) -> Result<(), RunControlError> {
            db.0.lock().unwrap().push(format!("cancel:{run_id}"));
            Ok(())
        }

        async fn retire(
            &self,
            db: &FakeDb,
            run_id: &str,
            reason: &str,
        ) -> Result<(), RunControlError> {
            if reason.is_empty() {
                return Err(RunControlError {
                    run_id: run_id.into(),
                    source: "no reason".into(),
                });
            }
            db.0.lock()
                .unwrap()
                .push(format!("retire:{run_id}:{reason}"));
            Ok(())
        }
    }

    /// The port is object-safe and a domain holds it as `Arc<dyn RunControl<Db>>`;
    /// each write goes through the caller's connection.
    #[tokio::test]
    async fn a_domain_stops_a_run_through_the_trait_object() {
        let control: Arc<dyn RunControl<FakeDb>> = Arc::new(Recording);
        let db = FakeDb::default();
        control.request_cancel(&db, "r1").await.unwrap();
        control.retire(&db, "r1", "overdue").await.unwrap();
        assert_eq!(
            *db.0.lock().unwrap(),
            vec!["cancel:r1".to_string(), "retire:r1:overdue".to_string()]
        );
    }

    /// A refusal names the run and keeps the adapter's error as its source.
    #[tokio::test]
    async fn a_refusal_names_the_run_and_keeps_its_source() {
        let err = Recording
            .retire(&FakeDb::default(), "r1", "")
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "could not stop run r1: no reason");
        assert!(std::error::Error::source(&err).is_some());
    }
}
