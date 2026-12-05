//! One function invocation's `ctx.oltp.{query,exec}` statements reuse one
//! tenant connection, each still in its own transaction, and the invocation
//! closes it when it ends (`host/oltp_ops.rs`,
//! `agentic_connector::postgres_tx::sessions`).
//!
//! A published function reports which backend ran each statement, by pid and
//! start time, around statements that leave session state behind, one that
//! fails, and three sent at once. The tenant is provisioned on the control
//! plane's cluster as `custom_app_functions_shape_zoo_oltp` does, so the test
//! then watches that cluster's `pg_stat_activity` for those backends to go.

use std::time::Duration;

use agentic_connector::{DatabaseConnector, PostgresConnector};
use futures::FutureExt as _;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::common::admin_url;
use crate::custom_app_functions_fixture::{
    FunctionSpec, publish_app, seeded_tenant, throwaway_org,
};
use crate::custom_app_functions_shape_zoo::{compile, read_through_in, write_config};
use crate::custom_app_functions_shape_zoo_oltp::AppStore;

const REUSE: &str = "oltp-reuse";

const REUSE_JS: &str = r#"
export default async (req, ctx) => {
  const backend = async () => {
    const [r] = await ctx.oltp.query(
      "SELECT pg_backend_pid()::int8 AS pid, " +
      "(extract(epoch FROM backend_start) * 1000000)::int8::text AS started " +
      "FROM pg_catalog.pg_stat_activity WHERE pid = pg_backend_pid()");
    return `${r.pid}@${r.started}`;
  };
  const one = async (sql, params) => (await ctx.oltp.query(sql, params))[0].v;
  const out = { sequential: [await backend(), await backend(), await backend()] };
  out.workMem = await one("SELECT current_setting('work_mem') AS v");
  await ctx.oltp.exec("SET work_mem = '7MB'");
  await ctx.oltp.exec("SELECT pg_catalog.pg_advisory_lock(4711)");
  out.workMemAfter = await one("SELECT current_setting('work_mem') AS v");
  out.locksAfter = await one(
    "SELECT count(*)::int8 AS v FROM pg_catalog.pg_locks " +
    "WHERE locktype = 'advisory' AND pid = pg_backend_pid()");
  out.afterState = await backend();
  try {
    await ctx.oltp.query("SELECT 1/0 AS v");
    out.failed = false;
  } catch (err) {
    out.failed = true;
  }
  out.afterFailure = [await backend(), await backend()];
  out.concurrent = await Promise.all(
    ["a", "b", "c"].map((mark) => one("SELECT $1::text AS v", [mark])));
  return Response.json(out);
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![FunctionSpec {
        name: REUSE,
        manifest: json!({ "route": true, "timeoutSeconds": 60, "oltp": { "enabled": true } }),
        js: REUSE_JS,
    }]
}

#[tokio::test]
async fn a_function_invocation_reuses_one_oltp_connection_and_closes_it() {
    let t = throwaway_org(&seeded_tenant().await).await;
    let slug = format!("oltp-reuse-{}", &Uuid::new_v4().simple().to_string()[..8]);
    // `ctx.oltp` needs no warehouse; any compiled config will do.
    let root = write_config("  - name: duck\n    type: duckdb\n    path: zoo.duckdb\n");
    let workspace = compile(&t, root.path()).await;
    let store = AppStore::new(&t, &slug).await;
    let outcome = std::panic::AssertUnwindSafe(async {
        store.provision(workspace).await;
        publish_app(&t, &slug, workspace, &functions()).await;
        let got = read_through_in(&t.org_slug, &slug, REUSE, json!({})).await;
        check(&got).await;
    })
    .catch_unwind()
    .await;
    store.cleanup().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn check(got: &Map<String, Value>) {
    let ids = |key: &str| -> Vec<String> {
        got[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key}: {got:?}"))
            .iter()
            .map(|id| id.as_str().expect("a backend id").to_string())
            .collect()
    };
    let sequential = ids("sequential");
    let first = &sequential[0];
    assert!(
        sequential.iter().all(|id| id == first),
        "three statements, one connection: {sequential:?}"
    );
    // A statement's `SET` and session advisory lock end with it; the
    // connection they ran on is reset and kept.
    assert_eq!(got["workMemAfter"], got["workMem"], "{got:?}");
    assert_eq!(got["locksAfter"], json!(0), "{got:?}");
    assert_eq!(got["afterState"].as_str(), Some(first.as_str()), "{got:?}");
    // A failed statement's connection is closed; the next opens one and
    // keeps it.
    assert_eq!(got["failed"], json!(true), "{got:?}");
    let after_failure = ids("afterFailure");
    assert_ne!(&after_failure[0], first, "{got:?}");
    assert_eq!(after_failure[0], after_failure[1], "{got:?}");
    assert_eq!(got["concurrent"], json!(["a", "b", "c"]), "{got:?}");
    // The invocation is over: every connection it opened is closed.
    let admin = admin_url().await;
    for id in [first, &after_failure[0]] {
        assert_closed(&admin, id).await;
    }
}

/// Wait for the backend `id` (`pid@start`) to be gone from the cluster: the
/// server ends it once the socket closes, on its own time. A condition,
/// polled, with a bound only a connection left open reaches.
async fn assert_closed(admin: &str, id: &str) {
    let (pid, started) = id.split_once('@').expect("pid@start");
    let pid: i64 = pid.parse().expect("a pid");
    // A start time the function could not read would match no backend, and
    // pass as closed.
    started.parse::<i64>().expect("a backend start time");
    let observer = PostgresConnector::from_dsn(admin, false).expect("observer");
    for _ in 0..200 {
        let mut tx = observer.begin_transaction().await.expect("observe");
        let rows = tx
            .query(
                "SELECT count(*)::int8 AS n FROM pg_catalog.pg_stat_activity WHERE pid = $1 \
                 AND (extract(epoch FROM backend_start) * 1000000)::int8::text = $2",
                &[json!(pid), json!(started)],
            )
            .await
            .expect("observe");
        tx.rollback().await.expect("close the observer");
        if rows[0]["n"].as_i64() == Some(0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("backend {id} is still connected after the invocation ended");
}
