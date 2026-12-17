//! A pipeline's source may make the server connect only to the public
//! internet or a host the operator allows (`agentic_airway::egress`): the
//! queued run and a preview sample both refuse anything else, at the one
//! connector factory both reach after every secret is resolved.

use agentic_core::delegation::TaskOutcome;
use uuid::Uuid;

use super::fixture::{run_production, run_sample};
use super::{is_done, toast_stub, unique};
use crate::airway_run_test::test_db;

fn rest(name: &str, base_url: &str) -> String {
    format!(
        "name: {name}
source:
  kind: rest_api
  config:
    base_url: {base_url}
    endpoints:
      - name: items
        path: /items
destination:
  kind: memory
  config:
    dataset_name: scratch
"
    )
}

fn refused(outcome: &TaskOutcome) -> bool {
    matches!(outcome, TaskOutcome::Failed(m)
        if m.contains("refused") && m.contains("OXY_AIRWAY_EGRESS_ALLOW_HOSTS"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_and_a_sample_refuse_hosts_off_the_public_internet() {
    let Some(db) = test_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let ws = Uuid::new_v4();
    // The control: the stub installs `127.0.0.1` as an allowed host, and a
    // rest_api source on it runs (it answers `[]`, so nothing lands).
    let allowed = toast_stub::serve().await;
    let control = rest(&unique("it_egress_ok"), &allowed);
    assert!(is_done(&run_production(&db, ws, &control).await));

    for base_url in [
        "http://169.254.169.254/latest/meta-data",
        "http://169.254.170.23/v1/credentials",
        "http://localhost:9/",
        "http://kube-dns.kube-system.svc.cluster.local/",
    ] {
        let yaml = rest(&unique("it_egress"), base_url);
        let outcome = run_production(&db, ws, &yaml).await;
        assert!(refused(&outcome), "run of {base_url}: {outcome:?}");
        let (_, outcome, _) = run_sample(&db, ws, &yaml).await;
        assert!(refused(&outcome), "sample of {base_url}: {outcome:?}");
    }
}
