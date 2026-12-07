//! The whole read plane loop through the real route, on a real Postgres app
//! database: a `readOnly` + `reactive` function's result is kept from what the
//! host recorded it read (nothing is hand-built), answered from memory and
//! `304`ed, dropped by a write another function makes to a table it read, and
//! dropped by a project-wide announcement (what a migration or a pointer move
//! sends).
//!
//! **Time.** A new build keeps no result until it has been known for
//! `GATE_SETTLE` (1.1 s, a constant) and the flag's last change is a flag
//! refresh and `GATE_SETTLE` old (`read_plane::settle`). The refresh is the
//! one seam: `OXY_FEATURE_FLAG_REFRESH_MS`, read once per process (nextest
//! gives each test its own), so this test runs it at 50 ms and pays the real
//! `GATE_SETTLE` wait once, about 1.5 s. Nothing in production code is
//! bypassed.

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures::FutureExt as _;
use oxy_api_custom_apps::custom_apps_functions::read_plane::wire;
use oxy_api_custom_apps::serve::fn_events::listener;
use oxy_custom_apps::planes::read_plane_notify::GATE_SETTLE;
use serde_json::{Value, json};
use uuid::Uuid;

use super::route::{header, set_mode};
use crate::custom_app_functions_fixture::{
    FnCall, FunctionSpec, Tenant, call_function_with, invocations, publish_app, seeded_tenant,
    throwaway_org,
};
use crate::custom_app_functions_shape_zoo::{compile, write_config};
use crate::custom_app_functions_shape_zoo_oltp::AppStore;

const READER: &str = "read-orders";
const WRITER: &str = "add-order";

const READER_JS: &str = r#"
export default async (req, ctx) =>
  Response.json({ orders: await ctx.oltp.query("SELECT label FROM orders ORDER BY id") });
"#;

const WRITER_JS: &str = r#"
export default async (req, ctx) => {
  await ctx.oltp.exec("INSERT INTO orders (label) VALUES ('b')");
  return Response.json({ ok: true });
};
"#;

fn functions() -> Vec<FunctionSpec> {
    vec![
        FunctionSpec {
            name: READER,
            manifest: json!({
                "route": true,
                "readOnly": true,
                "reactive": { "maxAgeSeconds": 120 },
                "oltp": { "enabled": true },
            }),
            js: READER_JS,
        },
        FunctionSpec {
            name: WRITER,
            manifest: json!({ "route": true, "oltp": { "enabled": true } }),
            js: WRITER_JS,
        },
    ]
}

async fn read(t: &Tenant, app: &str, extra: &[(&str, &str)]) -> FnCall {
    let mut headers = vec![(wire::MODE_HEADER, wire::MODE_QUERY)];
    headers.extend_from_slice(extra);
    call_function_with(&t.org_slug, app, READER, json!({}), &headers).await
}

/// How many times the reader ran: a hit writes no invocation row.
async fn runs(t: &Tenant, app_id: Uuid) -> usize {
    invocations(&t.db, app_id, READER).await.len()
}

fn labels(call: &FnCall) -> Value {
    call.frame("data").expect("a result")["orders"].clone()
}

/// Read until the answer is no longer from the cache: the invalidation
/// travels through `NOTIFY` and this process's listener, so it lands a moment
/// after the call that sent it. A condition, not a sleep.
async fn read_until_dropped(t: &Tenant, app: &str) -> FnCall {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let call = read(t, app, &[]).await;
        if header(&call, wire::CACHE_HEADER) != Some("hit") {
            return call;
        }
        assert!(Instant::now() < deadline, "the cache was never dropped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The cache header of a call.
fn cache(call: &FnCall) -> Option<&str> {
    header(call, wire::CACHE_HEADER)
}

/// 1 and 2: the first request runs and is kept under what the host recorded;
/// the second is answered from memory, with no run and no invocation row.
/// Answers the etag.
async fn kept_then_answered_from_memory(t: &Tenant, app: &str, app_id: Uuid) -> String {
    let first = read(t, app, &[]).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.raw);
    assert_eq!(cache(&first), Some("miss"), "{}", first.raw);
    assert_eq!(labels(&first), json!([{ "label": "a" }]));
    let etag = header(&first, "etag")
        .expect("a success carries its etag")
        .to_string();
    assert!(header(&first, wire::DEPS_HEADER).is_some_and(|d| d.len() == 16));
    assert_eq!(header(&first, wire::MAX_AGE_HEADER), Some("120"));
    let ran = runs(t, app_id).await;

    let second = read(t, app, &[]).await;
    assert_eq!(cache(&second), Some("hit"), "{}", second.raw);
    assert_eq!(labels(&second), labels(&first));
    assert_eq!(header(&second, "etag"), Some(etag.as_str()));
    assert_eq!(runs(t, app_id).await, ran, "a hit ran nothing");
    etag
}

/// 3: a caller holding the etag gets a `304`, and nothing runs.
async fn revalidated(t: &Tenant, app: &str, app_id: Uuid, etag: &str) {
    let ran = runs(t, app_id).await;
    let held = read(t, app, &[("if-none-match", etag)]).await;
    assert_eq!(held.status, StatusCode::NOT_MODIFIED);
    assert_eq!(cache(&held), Some("revalidated"));
    assert_eq!(runs(t, app_id).await, ran);
}

/// 4: another function writes to the table the first one read, and the next
/// read is a miss with the new row, kept again.
async fn dropped_by_a_write(t: &Tenant, app: &str) -> FnCall {
    let wrote = call_function_with(&t.org_slug, app, WRITER, json!({}), &[]).await;
    assert_eq!(wrote.status, StatusCode::OK, "{}", wrote.raw);
    let fresh = read_until_dropped(t, app).await;
    assert_eq!(cache(&fresh), Some("miss"), "{}", fresh.raw);
    assert_eq!(labels(&fresh), json!([{ "label": "a" }, { "label": "b" }]));
    let again = read(t, app, &[]).await;
    assert_eq!(cache(&again), Some("hit"), "kept again");
    fresh
}

/// 5: a migration (or a pointer move) announces its project through the
/// publisher's real invalidator, and drops it.
async fn dropped_by_a_migration(t: &Tenant, app: &str, project: Uuid, fresh: &FnCall) {
    crate::publisher()
        .announce_project_wide(project, "migration")
        .await;
    let migrated = read_until_dropped(t, app).await;
    assert_eq!(cache(&migrated), Some("miss"), "{}", migrated.raw);
    assert_eq!(labels(&migrated), labels(fresh));
}

#[tokio::test]
async fn a_read_is_kept_from_what_it_read_and_dropped_by_a_write_or_a_migration() {
    // Safety: nextest runs each test in its own process, so this env write is
    // not shared; set before anything reads the flag refresh interval.
    unsafe { std::env::set_var("OXY_FEATURE_FLAG_REFRESH_MS", "50") };

    let t = throwaway_org(&seeded_tenant().await).await;
    let slug = format!("fn-loop-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let root = write_config("  - name: duck\n    type: duckdb\n    path: loop.duckdb\n");
    let workspace = compile(&t, root.path()).await;
    let store = AppStore::new(&t, &slug).await;
    let outcome = std::panic::AssertUnwindSafe(async {
        store.provision(workspace).await;
        let create = "CREATE TABLE orders (id serial PRIMARY KEY, label text)";
        store.exec(&t, create).await;
        store
            .exec(&t, "INSERT INTO orders (label) VALUES ('a')")
            .await;
        let app_id = publish_app(&t, &slug, workspace, &functions()).await.app_id;

        set_mode(&t, "serve").await;
        crate::read_plane_fanout::install_process_listener();
        listener::attached(Duration::from_secs(10))
            .await
            .expect("the process's listener attaches");
        // The build and the flag are new: this run is not kept, and the wait
        // is the settle window itself.
        let warm = read(&t, &slug, &[]).await;
        assert_eq!(warm.status, StatusCode::OK, "{}", warm.raw);
        tokio::time::sleep(GATE_SETTLE + Duration::from_millis(400)).await;

        let etag = kept_then_answered_from_memory(&t, &slug, app_id).await;
        revalidated(&t, &slug, app_id, &etag).await;
        let fresh = dropped_by_a_write(&t, &slug).await;
        dropped_by_a_migration(&t, &slug, workspace, &fresh).await;
    })
    .catch_unwind()
    .await;
    store.cleanup().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
