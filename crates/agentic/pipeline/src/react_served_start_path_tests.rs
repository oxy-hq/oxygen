//! The work a served start does before its first model call: the build's
//! preflight runs once (the start's check), and the read-only readiness
//! probes run at once yet refuse on the same database every time.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use tokio::sync::Barrier;

use super::super::{ServeCheck, ServedInputs, build_served, serves_react};
use super::{RUN_ID, fresh_pick, inputs};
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

/// A fresh start's check runs the build's preflight and hands its inputs to
/// the build, which does not run it again: one readiness probe per run. A
/// build of inputs no check passed (a resume, a continued start) still runs
/// it.
#[tokio::test]
async fn a_served_start_runs_the_preflight_once() {
    let (inputs, probes) = counted(true);
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let (db, dir) = (
        sea_orm::DatabaseConnection::default(),
        tempfile::tempdir().unwrap(),
    );
    let pick = fresh_pick(true, true, false).await;
    let check = ServeCheck {
        platform: &NoPlatform,
        config: &config,
        inputs,
        base_dir: dir.path(),
    };
    let served = serves_react(&db, RUN_ID, &pick, check)
        .await
        .expect("served on react");
    assert!(served.preflighted);
    assert_eq!(probes.load(Ordering::SeqCst), 1, "the start's check");

    let unchecked = ServedInputs {
        preflighted: false,
        ..served.clone()
    };
    build_served(&NoPlatform, &db, &config, served, dir.path())
        .await
        .unwrap_or_else(|e| panic!("builds: {e}"));
    assert_eq!(probes.load(Ordering::SeqCst), 1, "the build reuses it");

    build_served(&NoPlatform, &db, &config, unchecked, dir.path())
        .await
        .unwrap_or_else(|e| panic!("builds: {e}"));
    assert_eq!(
        probes.load(Ordering::SeqCst),
        2,
        "an unchecked build runs it"
    );
}

/// A start the check refuses goes to the FSM once, counted once, with the
/// readiness probed once.
#[tokio::test]
async fn a_refused_start_is_refused_once() {
    use crate::fsm_fallback::tests::capture;
    let (inputs, probes) = counted(false);
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let db = sea_orm::DatabaseConnection::default();
    let pick = fresh_pick(true, true, false).await;
    let (captured, _guard) = capture();
    let check = ServeCheck {
        platform: &NoPlatform,
        config: &config,
        inputs,
        base_dir: std::path::Path::new("."),
    };
    assert!(serves_react(&db, RUN_ID, &pick, check).await.is_none());
    assert_eq!(captured.one()["reason"], "read_only_not_ready");
    assert_eq!(probes.load(Ordering::SeqCst), 1);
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
    let refusal = crate::react_run::refusal(&config, &ctx, base_dir);
    let refused = tokio::time::timeout(Duration::from_secs(60), refusal)
        .await
        .expect("the probes ran one at a time")
        .expect_err("both databases refuse");
    let reason = String::from(refused);
    assert!(reason.contains("cannot use a "), "{reason}");
    assert!(reason.contains("a is not ready"), "{reason}");
}
