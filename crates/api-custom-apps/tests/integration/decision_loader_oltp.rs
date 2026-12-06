//! A decision belongs to no app, so its loaders read as the workspace and reach no app's
//! store: `ctx.oltp` is refused, reads and writes alike, even beside an app whose store is
//! provisioned for real (`staging_functions_oltp::OltpApp`) and whose rows are checked to
//! be untouched. The module is opened by the real `DecisionHost` from a decision build.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-custom-apps --test integration -E 'test(decision_loader)'`

use oxy_api_custom_apps::custom_apps_build_store::put_build;
use oxy_api_custom_apps::custom_apps_functions::decision::DecisionHost;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::decision_seam::{
    DECISION_MODULE_PATH, DecisionModuleHost, OpenDecisionModule,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::custom_app_functions_fixture::FunctionSpec;
use crate::staging_functions_oltp::{OltpApp, oltp_manifest, run_then_cleanup};

const BUILD: &str = "decision-1";

/// A route function declaring `oltp`: the app has a store, which a decision still cannot read.
const READER_JS: &str = "export default async () => Response.json({});";

/// `currentParameters` tries a read and a write that returns rows; each error comes back.
const LOADERS_JS: &str = r#"
const attempt = async (f) => {
  try { return await f(); } catch (e) { return { error: String(e && e.message ? e.message : e) }; }
};
export const currentParameters = async (ctx) => ({
  read: await attempt(async () => (await ctx.oltp.query("select count(*)::int as n from orders"))[0].n),
  deleted: await attempt(() => ctx.oltp.query("delete from orders returning id")),
});
export const initialState = async () => ({ state: {} });
"#;

/// Store the module as `oxyc decision publish` does, open it as a production run does and
/// call `currentParameters`.
async fn loaders_answer(app: &OltpApp) -> Value {
    let store_id = Uuid::new_v4();
    put_build(
        store_id,
        BUILD,
        vec![(
            DECISION_MODULE_PATH.to_string(),
            LOADERS_JS.as_bytes().to_vec(),
        )],
    )
    .await
    .expect("the build is stored");
    let host = DecisionHost::new(
        crate::query_executor(),
        crate::usage_sink(),
        crate::app_events_host(),
        crate::env_homes(),
    );
    let opened = host
        .open(OpenDecisionModule {
            org_id: app.t.org_id,
            project_id: app.workspace,
            decision: "stock".into(),
            store_id,
            build_id: BUILD.to_string(),
            module_path: DECISION_MODULE_PATH.to_string(),
            environment: AppEnvironment::Production,
            seed: 0,
            heap_mb: 64,
        })
        .await
        .expect("the module opens");
    let mut session = opened.session;
    tokio::task::spawn_blocking(move || session.call_json("currentParameters", json!([])))
        .await
        .expect("the loader thread")
        .expect("currentParameters answers")
}

fn error_of(got: &Value, key: &str) -> String {
    got[key]["error"].as_str().unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_loader_reaches_no_app_store() {
    let reader = vec![FunctionSpec {
        name: "reader",
        manifest: oltp_manifest(),
        js: READER_JS,
    }];
    let app = OltpApp::provision(&reader).await;
    run_then_cleanup(&app, async {
        let got = loaders_answer(&app).await;
        assert!(
            !error_of(&got, "read").is_empty(),
            "a decision's loader reads no app's rows: {got}"
        );
        assert!(
            !error_of(&got, "deleted").is_empty(),
            "nor writes them: {got}"
        );
        assert_eq!(
            app.order_count().await,
            1,
            "nothing was deleted or inserted"
        );
    })
    .await;
}
