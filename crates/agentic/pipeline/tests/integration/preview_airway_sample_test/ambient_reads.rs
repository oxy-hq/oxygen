//! A pipeline reads with the server's own credentials only inside its
//! workspace's upload zone or an operator prefix (`agentic_airway::ambient_read`):
//! the queued run and a preview sample both refuse anything else, at the one
//! connector factory both reach after `base_path` is final.

use agentic_core::delegation::TaskOutcome;
use uuid::Uuid;

use super::fixture::{run_production, run_sample, users};
use super::{is_done, unique};
use crate::airway_run_test::test_db;

fn reading(name: &str, base_path: &str) -> String {
    format!(
        "name: {name}
source:
  kind: filesystem
  config:
    base_path: {base_path}
    pattern: \"*\"
    format: jsonl
    table_name: users
destination:
  kind: memory
  config:
    dataset_name: scratch
"
    )
}

fn refused(outcome: &TaskOutcome) -> bool {
    matches!(outcome, TaskOutcome::Failed(m) if m.contains("server's own credentials"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_and_a_sample_refuse_reads_outside_the_workspace() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    // The control: `users` installs this process's temp dir as an operator
    // prefix, and a pipeline under it runs.
    let (_dir, control) = users(&unique("it_ambient_ok"));
    assert!(is_done(&run_production(&db, ws, &control).await));

    for base_path in [
        "/proc/self",
        "s3://oxy-dev-source-uploads/00000000-0000-0000-0000-000000000000/ubereats/p",
        "s3://oxy-dev-customer-apps/some-app",
    ] {
        let yaml = reading(&unique("it_ambient"), base_path);
        let outcome = run_production(&db, ws, &yaml).await;
        assert!(refused(&outcome), "run of {base_path}: {outcome:?}");
        let (_, outcome, _) = run_sample(&db, ws, &yaml).await;
        assert!(refused(&outcome), "sample of {base_path}: {outcome:?}");
    }
}
