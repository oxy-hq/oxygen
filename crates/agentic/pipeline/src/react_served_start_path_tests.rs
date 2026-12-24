//! The work a served start does before its first model call: the read-only
//! checks run once per run and all at once, yet refuse on the same database
//! every time.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use tokio::sync::Barrier;

use super::super::{ServedInputs, build_served};
use super::inputs;
use crate::ThinkingMode;
use crate::react_run::tests::NoPlatform;

/// A read-only database that counts its readiness probes and answers each
/// with `ready`.
struct Counted {
    probes: Arc<AtomicUsize>,
    ready: bool,
}

#[async_trait::async_trait]
impl DatabaseConnector for Counted {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult::empty())
    }

    fn supports_read_only(&self) -> bool {
        true
    }

    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        match self.ready {
            true => Ok(()),
            false => Err(ConnectorError::Other(
                "connect as a least-privilege role".into(),
            )),
        }
    }
}

/// [`inputs`] on one [`Counted`] database, and its probe count.
fn counted(ready: bool) -> (ServedInputs, Arc<AtomicUsize>) {
    let probes = Arc::new(AtomicUsize::new(0));
    let pg = Counted {
        probes: probes.clone(),
        ready,
    };
    let inputs = ServedInputs {
        connectors: HashMap::from([("pg".to_string(), Arc::new(pg) as Arc<dyn DatabaseConnector>)]),
        databases: vec!["pg".into()],
        ..inputs(ThinkingMode::Auto)
    };
    (inputs, probes)
}

/// A served build asks each database once whether it is read-only, whether
/// the answer lets the run start or refuses it.
#[tokio::test]
async fn a_served_build_checks_each_database_once() {
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let (db, dir) = (
        sea_orm::DatabaseConnection::default(),
        tempfile::tempdir().unwrap(),
    );
    for ready in [true, false] {
        let (inputs, probes) = counted(ready);
        let built = build_served(&NoPlatform, &db, &config, inputs, dir.path()).await;
        assert_eq!(built.is_ok(), ready);
        assert_eq!(probes.load(Ordering::SeqCst), 1, "ready: {ready}");
    }
}

/// Waits at `barrier` with every other database's probe, then answers with
/// `refusal` after `after`.
struct Gated {
    barrier: Arc<Barrier>,
    after: Duration,
    refusal: &'static str,
}

#[async_trait::async_trait]
impl DatabaseConnector for Gated {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        Ok(ExecutionResult::empty())
    }

    fn supports_read_only(&self) -> bool {
        true
    }

    async fn read_only_ready(&self) -> Result<(), ConnectorError> {
        self.barrier.wait().await;
        tokio::time::sleep(self.after).await;
        Err(ConnectorError::Other(self.refusal.into()))
    }
}

/// The readiness probes run at once: each waits for the other before it
/// answers, so probing one at a time would never finish. `b` fails first,
/// yet the refusal names `a`, the first failing database in name order.
#[tokio::test(start_paused = true)]
async fn readiness_probes_run_at_once_and_refuse_in_name_order() {
    let barrier = Arc::new(Barrier::new(2));
    let gated = |after: u64, refusal| {
        Arc::new(Gated {
            barrier: barrier.clone(),
            after: Duration::from_secs(after),
            refusal,
        }) as Arc<dyn DatabaseConnector>
    };
    let ctx = BuildContext {
        extra_connectors: HashMap::from([
            ("a".to_string(), gated(1, "a is not ready")),
            ("b".to_string(), gated(0, "b is not ready")),
        ]),
        ..BuildContext::default()
    };
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let base_dir = std::path::Path::new(".");
    let refusal = crate::react_refusal::refusal(
        &config,
        &ctx,
        base_dir,
        crate::react_mode::RunMode::answers(true),
    );
    let refused = tokio::time::timeout(Duration::from_secs(60), refusal)
        .await
        .expect("the probes ran one at a time")
        .expect_err("both databases refuse");
    let reason = refused.to_string();
    assert!(reason.contains("confirm that a is"), "{reason}");
    assert!(reason.contains("a is not ready"), "{reason}");
}
