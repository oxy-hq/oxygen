//! `custom_apps_seams`' tests, out of its file to keep it under the size limit.

use super::*;
use axum::body::Body;
use axum::http::{Request, header};
use axum::routing::get;
use tower::ServiceExt;

/// HTML is left to the handler's memoised brotli copy; everything else on
/// the mount is still compressed here.
#[tokio::test]
async fn custom_app_compression_skips_html_but_not_other_text() {
    let body = "x".repeat(4096);
    let page = body.clone();
    let app = Router::new()
        .route(
            "/page",
            get(move || {
                let page = page.clone();
                async move { ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], page) }
            }),
        )
        .route(
            "/x.js",
            get(move || {
                let body = body.clone();
                async move { ([(header::CONTENT_TYPE, "application/javascript")], body) }
            }),
        )
        .layer(custom_app_compression());
    let encoding = |path: &'static str| {
        let app = app.clone();
        async move {
            app.oneshot(
                Request::get(path)
                    .header("accept-encoding", "br")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(|v| v.to_str().unwrap().to_string())
        }
    };
    assert_eq!(
        encoding("/page").await,
        None,
        "html is not re-compressed per request"
    );
    assert_eq!(encoding("/x.js").await.as_deref(), Some("br"));
}

/// The task kinds the fleet knew before this list was handed in, plus the
/// usage backfill, the queued ask and the automation run (both registered
/// in `oxy-app` until their executors moved to `oxy-api-custom-apps`,
/// 2026-11-14), the app events relay, the OLTP change stream relay, a
/// build's promote checks (2026-11-20), what follows a failed production
/// check and the checks' advisory notes (both 2026-11-22), less the queued
/// ask (B3), the automation run (B4) and the function job (B4b), which need
/// the driver ports and so are registered by `drivers::driver_tasks` (depth
/// agentic-4). A kind added
/// here, or dropped, is a change to what a worker can run, so it is spelled
/// out rather than derived from the constants it is built from.
#[test]
fn the_task_kinds_are_exactly_these_fifteen() {
    let mut kinds: Vec<&str> = tasks().iter().map(|t| t.kind).collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        [
            "app_events_relay",
            "app_table_watch",
            "custom_app_build_checks",
            "custom_app_build_checks_ai",
            "custom_app_env_oltp_branch",
            "custom_app_insights_ai",
            "custom_app_production_check_failed",
            "custom_app_replay_forget",
            "custom_app_sandbox_migrations",
            "custom_app_sandbox_oltp",
            "custom_app_sandbox_teardown",
            "custom_app_staging_migrations",
            "custom_app_usage_backfill",
            "custom_app_usage_purge",
            "oltp_changes_relay",
        ]
    );
}

/// Same for the background jobs every serve process starts. The storage
/// sweeper, the lifecycle check and the backfill sweep left this list for
/// `fleet_jobs` (2026-11-16): they were gated to the singleton pod, which
/// prod scaled to zero. `SurfaceSeams::require_custom_apps` refuses to start
/// without the ten it names.
#[test]
fn the_background_jobs_are_exactly_the_ten_every_serve_starts() {
    let mut names: Vec<&str> = background().iter().map(|b| b.name).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "custom_app_automation_run_sweep",
            "custom_app_cache_broadcast",
            "custom_app_fn_events_listener",
            "custom_app_function_hold_reconcile",
            "custom_app_function_limits",
            "custom_app_rooms",
            "custom_app_sandbox_maintenance",
            "custom_app_tail_listener",
            "custom_app_tracking_retention",
            "custom_app_usage_drain",
        ]
    );
}

/// The fleet jobs `oxy worker` starts. Exactly the list `oxy-app` requires,
/// so a worker refuses to boot rather than run without one.
#[test]
fn the_fleet_jobs_are_exactly_what_oxy_app_requires() {
    let names: Vec<&str> = fleet_jobs().iter().map(|j| j.name).collect();
    assert_eq!(names, crate::router::CUSTOM_APP_FLEET_JOBS);
    assert_eq!(crate::router::require_fleet_jobs(&fleet_jobs()), Ok(()));
}
