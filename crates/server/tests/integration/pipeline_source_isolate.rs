//! An app pipeline's source called for real (pipelines design §5.1, §5.2
//! step 3, §10): an app published with a `pipelineSource` function and a
//! `pipelines` block, and `pull_page` running that function in the V8
//! isolate under the `pipeline` trigger, as the `pipeline_page` executor
//! calls it.
//!
//! Each piece is the production one: `publish()` (with the manifest's
//! pipeline checks), `resolve_pipeline` reading the served build, the
//! function hosts and query executor the root builds, the isolate and the
//! invocation row.
//!
//! The page itself must never reach Oxy's Postgres: the invocation row keeps
//! no `result_body`.

use std::sync::Arc;
use std::time::Duration;

use crate::publishing::publish;
use chrono::Utc;
use entity::{app_function_invocations, org_members, organizations};
use flate2::Compression;
use flate2::write::GzEncoder;
use oxy_api_custom_apps_functions::pipeline_source::{SourceFunction, pull_page, resolve_pipeline};
use oxy_api_custom_apps_publish::custom_apps_publish::{OrgRef, PublishInput};
use oxy_authn::user::{LOCAL_GUEST_EMAIL, UserService};
use oxy_authz::Identity;
use oxy_server::dev::seed::fixture as seed;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use serde_json::{Value, json};
use std::io::Write;
use uuid::Uuid;

use crate::common::{Schema, demo_workspace_id, examples_path, test_db_with};

const APP: &str = "acme-pulls";
const FUNCTION: &str = "pull-acme";

/// Two pages of two records each, by cursor; the resource, the limits and
/// the timeout are echoed back. A `refuse` cursor answers with the source's
/// own refusal.
const PULL_JS: &str = r#"
export default async (req, ctx) => {
  const { resource, cursor, limits, timeoutSeconds } = JSON.parse(req.body);
  if (cursor?.refuse) {
    return Response.json({ error: { code: "auth_revoked", message: "the Acme token was revoked" } });
  }
  const at = cursor?.at ?? 0;
  const records = [0, 1].map((i) => ({
    id: at + i, resource, limits, timeoutSeconds, name: `Acme item ${at + i}`,
  }));
  return Response.json({ records, cursor: { at: at + 2 }, hasMore: at < 2 });
};
"#;

fn manifest() -> Value {
    json!({
        "schemaVersion": 2,
        "slug": APP,
        "functions": { FUNCTION: { "pipelineSource": true, "timeoutSeconds": 60 } },
        "pipelines": {
            "acme": {
                "source": FUNCTION,
                "destination": "airhouse",
                "limits": { "recordsPerPage": 100 },
                "resources": { "events": { "disposition": "append" } }
            }
        }
    })
}

fn bundle() -> Vec<u8> {
    let manifest = manifest().to_string();
    let files: [(&str, &[u8]); 3] = [
        (
            "index.html",
            b"<!doctype html><html><head><title>acme</title></head><body></body></html>",
        ),
        ("oxy-app.json", manifest.as_bytes()),
        ("functions/pull-acme.js", PULL_JS.as_bytes()),
    ];
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, path, bytes)
            .expect("append file");
    }
    let mut gz = tar.into_inner().expect("finish tar");
    gz.flush().expect("flush gzip");
    gz.finish().expect("finish gzip")
}

fn own_db(db: &DatabaseConnection) -> impl oxy_authn::ports::AuthDb + 'static {
    let db = db.clone();
    move || std::future::ready(Ok::<_, oxy_shared::errors::OxyError>(db.clone()))
}

async fn local_org(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let org = organizations::Entity::find()
        .filter(organizations::Column::Slug.eq("local"))
        .one(db)
        .await
        .expect("query org")
        .expect("seed_demo creates the local org")
        .id;
    let guest = UserService::get_or_create_user(
        own_db(db),
        &Identity {
            user_id: None,
            email: LOCAL_GUEST_EMAIL.to_string(),
            name: Some("Local User".to_string()),
            picture: None,
        },
    )
    .await
    .expect("guest user");
    let now = Utc::now().fixed_offset();
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org),
        user_id: Set(guest.id),
        role: Set(org_members::OrgRole::Owner),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("guest owner");
    (org, guest.id)
}

async fn publish_app(org: Uuid, guest: Uuid) -> Uuid {
    publish(PublishInput {
        org_ref: Some(OrgRef::Id(org)),
        app_slug: APP.to_string(),
        project_id: demo_workspace_id(),
        branch: None,
        build_id: "acme-pulls-1".to_string(),
        name: None,
        promote: true,
        tarball: bundle(),
        manifest: None,
        source_repo: None,
        commit_sha: None,
        published_by: Some(guest),
        published_by_email: Some(LOCAL_GUEST_EMAIL.to_string()),
        publisher: Some(oxy_access::Caller::without_credential(
            guest,
            LOCAL_GUEST_EMAIL,
        )),
        machine_app_id: None,
        published_via: None,
        semantic_revision_id: None,
        confirm_schedule_removals: Vec::new(),
        sdk_version: None,
    })
    .await
    .expect("an app with a pipeline source publishes")
    .app_id
}

#[tokio::test]
async fn pipeline_source_a_page_is_pulled_through_the_isolate() {
    let db = test_db_with(Schema::All).await;
    seed::seed_demo(Some(examples_path()))
        .await
        .expect("seed_demo");
    let (org, guest) = local_org(&db).await;
    let app = publish_app(org, guest).await;

    let resolved = resolve_pipeline(&db, app, "production", "acme")
        .await
        .expect("the served build declares the pipeline");
    assert_eq!(resolved.source_function, FUNCTION);
    assert_eq!(
        resolved.source_timeout,
        Duration::from_secs(60),
        "the source's declared timeoutSeconds"
    );
    // The executor the scheduled-function worker builds, over detached driver
    // ports: the source seeds no Airway run.
    let executor = oxy_server::surface_contexts::custom_apps::DataPlaneQueryExecutor::new(
        oxy_server::runtime_host::runtime_host(),
        oxy_server::agentic_surface::detached_drivers().airway,
    );
    let hosts = oxy_server::custom_apps_function_hosts(
        Arc::new(executor),
        oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx::default(),
    );
    let source = SourceFunction {
        app_id: app,
        environment: &resolved.environment,
        function: &resolved.source_function,
        limits: resolved.spec.limits(),
        timeout: resolved.source_timeout,
    };

    let first = pull_page(
        (&db, hosts.clone()),
        source,
        ("events", None),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the first page");
    assert_eq!(first.records.len(), 2);
    assert_eq!(first.records[0]["resource"], "events");
    assert_eq!(
        first.records[0]["limits"],
        json!({ "recordsPerPage": 100, "pageBytes": 8388608, "cursorBytes": 4096 }),
        "the source is told the limits the host enforces, the manifest's over the defaults"
    );
    assert_eq!(
        first.records[0]["timeoutSeconds"], 60,
        "the source is told how long its run lasts"
    );
    assert_eq!(first.cursor, json!({ "at": 2 }));
    assert!(first.has_more);

    let second = pull_page(
        (&db, hosts.clone()),
        source,
        ("events", Some(&first.cursor)),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect("the second page");
    assert_eq!(second.records[0]["id"], 2, "the cursor reached the source");
    assert!(!second.has_more);

    let refused = pull_page(
        (&db, hosts),
        source,
        ("events", Some(&json!({ "refuse": true }))),
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .expect_err("the source refuses the page");
    assert_eq!(refused.code, "source_refused_page");
    assert_eq!(refused.message, "auth_revoked: the Acme token was revoked");
    assert!(!refused.retryable, "a source's own refusal is not retried");

    let rows = app_function_invocations::Entity::find()
        .filter(app_function_invocations::Column::AppId.eq(app))
        .all(&db)
        .await
        .expect("invocations");
    assert_eq!(rows.len(), 3, "one invocation per pull");
    for row in rows {
        assert_eq!(row.status, "success");
        assert_eq!(row.function_name, FUNCTION);
        assert!(
            row.result_body.is_none(),
            "a page never lands in Oxy's Postgres (§10)"
        );
    }
}
