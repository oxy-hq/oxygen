//! Every other write to an app's production or staging state is refused a
//! second time (sandbox agent credential design, decision 6, carried to the
//! writes the route allow-list alone refused).
//!
//! Promote, rollback, unpublish and delete — and the rest of the staff
//! console's writes to state a sandbox is not — never reach the authorization
//! model with an environment. Each handler takes the `RefuseSandboxAgent`
//! extractor, which shares no code with the route allow-list. Here the
//! allow-list is **gone**, as in `second_refusal`: the token is authenticated
//! and handed straight to the handler.
//!
//! The cases are held to `REFUSED_WRITES`, the table the route-catalog walk
//! holds to the mounted routes: a console write that is given the extractor
//! and a row is not finished until it has a case here.

use std::collections::BTreeSet;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::{MethodRouter, delete, patch, post, put};
use oxy_api_custom_apps::admin::app_publish_tokens as publish_tokens;
use oxy_api_custom_apps::admin::apps::access::set_app_access;
use oxy_api_custom_apps::admin::apps::functions_access::{
    set_function_access, set_functions_access,
};
use oxy_api_custom_apps::admin::apps::handlers as admin;
use oxy_api_custom_apps::admin::apps::llm_usage::set_llm_access;
use oxy_api_custom_apps::admin::apps::promotion_checks::set_promotion_checks;
use oxy_api_custom_apps::admin::apps::promotion_rule::set_promotion_rule;
use oxy_api_custom_apps::admin::apps::storage;
use oxy_api_custom_apps::custom_apps_agent_refusal::REFUSED_WRITES;
use oxy_api_custom_apps::custom_domains_admin as domains;
use oxy_server::custom_apps_environments_door::custom_apps_env_schedules::handlers as env_schedules;
use oxy_server::custom_apps_notifications_door::console_test as test_notification;
use oxy_server::custom_apps_operate_door::{oltp_changes, pipelines};
use oxy_server::custom_apps_publish_door::custom_apps_promote::handlers as promote;
use oxy_server::custom_apps_publish_door::custom_apps_publish_oidc::{
    delete_publisher, register_publisher,
};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::{Value, json};
use uuid::Uuid;

use super::fixture::{Agent, agent, app_model};
use super::second_refusal::{authenticated, sent};

/// One write to an app's production or staging state: its method, its route
/// template under `/api`, and the handler production mounts there, routed.
struct Write {
    method: &'static str,
    path: &'static str,
    handler: Router,
}

/// Over the surface's state as the seam builds it: the publisher the publish,
/// promote and rollback handlers take (domain CA3), and the console port the
/// console's moves reach the saga through (custom-apps split C10a).
fn write(
    method: &'static str,
    path: &'static str,
    handler: MethodRouter<oxy_api_custom_apps::CustomAppsState>,
) -> Write {
    Write {
        method,
        path,
        handler: Router::new()
            .route(path, handler)
            .with_state(crate::custom_apps_state()),
    }
}

/// [`write`] for a handler of `oxy-api-custom-apps-operate` (custom-apps split
/// C11b), over that surface's state as the seam builds it.
fn operate_write(
    method: &'static str,
    path: &'static str,
    handler: MethodRouter<oxy_server::custom_apps_operate_door::OperateState>,
) -> Write {
    Write {
        method,
        path,
        handler: Router::new()
            .route(path, handler)
            .with_state(crate::operate_state()),
    }
}

/// A promote checks write: its handler is `oxy-api-custom-apps-build-checks`'
/// (a sibling this crate may not name, domain CA3), so it is reached through
/// the routes production mounts at the `/customer-apps` nest, built by
/// `oxy-server`'s one door; `runner` picks the runner's five over the
/// console's four.
fn checks_write(method: &'static str, path: &'static str, runner: bool) -> Write {
    let (console, runners) = oxy_server::custom_apps_build_check_routers();
    let routes = if runner { runners } else { console };
    Write {
        method,
        path,
        handler: Router::new().nest("/customer-apps", routes),
    }
}

/// Every handler that takes the extractor, on every route it is mounted at.
fn fixed_state_writes() -> Vec<Write> {
    vec![
        write("POST", "/customer-apps", post(admin::create_app)),
        write("PATCH", "/customer-apps/{id}", patch(admin::update_app)),
        write("DELETE", "/customer-apps/{id}", delete(admin::delete_app)),
        write(
            "POST",
            "/customer-apps/{id}/publish",
            post(admin::publish_app),
        ),
        write(
            "DELETE",
            "/customer-apps/{id}/publish",
            delete(admin::unpublish_app),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/promotion-rule",
            put(set_promotion_rule),
        ),
        write("PUT", "/customer-apps/{id}/llm-access", put(set_llm_access)),
        write(
            "PUT",
            "/customer-apps/{id}/functions-access",
            put(set_functions_access),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/functions-access/{function}",
            put(set_function_access),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/catalog",
            put(oxy_api_custom_apps::admin::apps::catalog::list_app),
        ),
        write(
            "DELETE",
            "/customer-apps/{id}/catalog",
            delete(oxy_api_custom_apps::admin::apps::catalog::unlist_app),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/catalog/default",
            put(oxy_api_custom_apps::admin::apps::catalog_console::set_default),
        ),
        write(
            "POST",
            "/customer-apps/{id}/catalog/installs",
            post(oxy_api_custom_apps::admin::apps::catalog_console::install_into_org),
        ),
        write(
            "POST",
            "/customer-apps/{id}/catalog/installs/{install_id}/refresh",
            post(oxy_api_custom_apps::admin::apps::catalog_console::refresh_install),
        ),
        write(
            "POST",
            "/customer-apps/{id}/catalog/retire",
            post(oxy_api_custom_apps::admin::apps::catalog_console::retire),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/promotion-checks",
            put(set_promotion_checks),
        ),
        write(
            "POST",
            "/customer-apps/{id}/rollback",
            post(admin::rollback_app),
        ),
        write(
            "POST",
            "/customer-apps/{id}/environments/{name}/promote",
            post(promote::promote),
        ),
        checks_write(
            "POST",
            "/customer-apps/{id}/builds/{build}/checks/rerun",
            false,
        ),
        checks_write(
            "POST",
            "/customer-apps/{id}/builds/{build}/checks/claim",
            true,
        ),
        checks_write(
            "POST",
            "/customer-apps/{id}/builds/{build}/checks/functions/settle",
            true,
        ),
        checks_write(
            "POST",
            "/customer-apps/{id}/builds/{build}/checks/report",
            true,
        ),
        checks_write(
            "PUT",
            "/customer-apps/{id}/builds/{build}/checks/files/{name}",
            true,
        ),
        checks_write(
            "POST",
            "/customer-apps/{id}/builds/{build}/checks/changes/seen",
            false,
        ),
        write(
            "POST",
            "/customer-apps/{id}/environments/{name}/rollback",
            post(promote::rollback),
        ),
        write(
            "POST",
            "/customer-apps/batch/publish",
            post(admin::batch_publish_apps),
        ),
        write(
            "POST",
            "/customer-apps/batch/promote-latest",
            post(admin::batch_promote_latest_apps),
        ),
        write(
            "POST",
            "/customer-apps/batch/unpublish",
            post(admin::batch_unpublish_apps),
        ),
        write(
            "POST",
            "/customer-apps/batch/delete",
            post(admin::batch_delete_apps),
        ),
        write(
            "POST",
            "/customer-apps/storage/sweep",
            post(storage::sweep_now),
        ),
        write(
            "POST",
            "/customer-apps/{id}/storage/delete",
            post(storage::delete_objects),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/run",
            post(pipelines::run_pipeline),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/reset",
            post(pipelines::reset_pipeline),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/rewind",
            post(pipelines::rewind_pipeline),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/backfill",
            post(pipelines::backfill_pipeline),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/oltp-changes/resync",
            post(oltp_changes::resync),
        ),
        operate_write(
            "PUT",
            "/customer-apps/{id}/oltp-changes/interval",
            put(oltp_changes::set_interval),
        ),
        operate_write(
            "POST",
            "/customer-apps/{id}/oltp-changes/sync",
            post(oltp_changes::sync),
        ),
        write(
            "POST",
            "/customer-apps/{id}/publishers",
            post(register_publisher),
        ),
        write(
            "DELETE",
            "/customer-apps/{id}/publishers/{publisher_id}",
            delete(delete_publisher),
        ),
        write(
            "PUT",
            "/customer-apps/{id}/environments/{name}/schedules",
            put(env_schedules::set),
        ),
        write("PUT", "/customer-apps/{id}/access", put(set_app_access)),
        write(
            "POST",
            "/customer-apps/{id}/notification-test",
            post(test_notification::send_test_notification),
        ),
        write(
            "POST",
            "/customer-apps/{id}/domains",
            post(domains::add_domain),
        ),
        write(
            "DELETE",
            "/customer-apps/{id}/domains/{domain_id}",
            delete(domains::remove_domain),
        ),
        write(
            "POST",
            "/customer-apps/{id}/domains/{domain_id}/verify",
            post(domains::verify_domain),
        ),
        write(
            "POST",
            "/admin/app-publish-tokens",
            post(publish_tokens::create_token),
        ),
        write(
            "POST",
            "/admin/app-publish-tokens/{id}/revoke",
            post(publish_tokens::revoke_token),
        ),
    ]
}

/// A well-formed body for `path`, so that only the refusal stands between
/// the request and the write.
fn body_for(agent: &Agent, path: &str, staging: Uuid) -> Option<Value> {
    let body = match path {
        "/customer-apps" => json!({
            "name": "By Token", "org_id": agent.t.org_id,
            "project_id": agent.app.project_id, "scaffold_pr": false,
        }),
        "/customer-apps/{id}/rollback" => json!({ "build_id": staging }),
        "/customer-apps/{id}/catalog/installs" => json!({ "org_id": agent.t.org_id }),
        "/customer-apps/{id}/catalog/default" => json!({ "default": true }),
        batch if batch.starts_with("/customer-apps/batch/") => json!({ "ids": [agent.app.id] }),
        _ => return fixed_body(path),
    };
    Some(body)
}

/// The body for `path` when it names nothing of the test's own.
fn fixed_body(path: &str) -> Option<Value> {
    let body = match path {
        "/customer-apps/{id}" => json!({ "name": "Renamed By Token" }),
        "/customer-apps/{id}/environments/{name}/promote" => json!({ "from": "staging" }),
        "/customer-apps/{id}/environments/{name}/rollback" => json!({}),
        "/customer-apps/{id}/storage/delete" => json!({ "keys": ["uploads/x"] }),
        "/customer-apps/{id}/oltp-changes/resync" => json!({}),
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/reset" => {
            json!({ "confirm": "acme" })
        }
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/rewind" => {
            json!({ "to": { "cursor": null }, "force": true })
        }
        "/customer-apps/{id}/environments/{name}/pipelines/{pipeline}/backfill" => {
            json!({ "from": "2026-01-01", "to": "2026-02-01", "period": "week" })
        }
        "/customer-apps/{id}/oltp-changes/interval" => json!({ "seconds": 300 }),
        "/customer-apps/{id}/publishers" => json!({
            "repo_owner": "acme", "repo_owner_id": 1, "repo_name": "app",
            "workflow_ref": ".github/workflows/oxy-publish.yml", "environment": "production",
        }),
        _ => return settings_body(path),
    };
    Some(body)
}

/// The body for the settings-style routes of `fixed_body`.
fn settings_body(path: &str) -> Option<Value> {
    let body = match path {
        "/customer-apps/{id}/promotion-rule" => json!({ "require_second_person_to_promote": true }),
        "/customer-apps/{id}/promotion-checks" => json!({ "required": [] }),
        "/customer-apps/{id}/llm-access" => json!({ "paused": true }),
        "/customer-apps/{id}/functions-access" => json!({ "paused": true }),
        "/customer-apps/{id}/functions-access/{function}" => {
            json!({ "paused": true, "reason": "by token" })
        }
        "/customer-apps/{id}/access" => json!({ "visibility": "restricted" }),
        "/customer-apps/{id}/notification-test" => json!({ "kind": "list_overdue" }),
        "/customer-apps/{id}/environments/{name}/schedules" => json!({ "enabled": true }),
        "/admin/app-publish-tokens" => json!({ "name": "by token" }),
        "/customer-apps/{id}/domains" => json!({ "domain": "by-token.example.org" }),
        _ => return None,
    };
    Some(body)
}

/// The environment `{name}` names: production for a promote or a rollback —
/// the moves the token must never make — and staging for the schedules
/// switch, which production does not have.
fn environment_for(path: &str) -> &'static str {
    if path.ends_with("/schedules") {
        "staging"
    } else {
        "production"
    }
}

/// The request for `write`: `{id}` is the token's app, any other id is one
/// that names nothing.
fn request(
    write: &Write,
    body: Option<Value>,
    agent: &Agent,
    credential: (&str, &str),
) -> Request<Body> {
    let uri = write
        .path
        .replace("{id}", &agent.app.id.to_string())
        .replace("{name}", environment_for(write.path))
        .replace("{publisher_id}", &Uuid::new_v4().to_string())
        .replace("{build}", &Uuid::new_v4().to_string())
        .replace("{domain_id}", &Uuid::new_v4().to_string())
        .replace("{function}", "sync-menu")
        .replace("{pipeline}", "acme")
        .replace("{install_id}", &Uuid::new_v4().to_string());
    let request = Request::builder()
        .method(write.method)
        .uri(uri)
        .header(credential.0, credential.1);
    match body {
        Some(json) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string())),
        None => request.body(Body::empty()),
    }
    .expect("request")
}

/// What the writes above would change: the app's row, its builds, the fixed
/// environments, its promotion rule, its org's change-stream mark, and the
/// [`row_counts`].
async fn fixed_state(agent: &Agent) -> Value {
    let db = &agent.t.db;
    let app = app_model(db, agent.app.id).await;
    let mut builds: Vec<Uuid> = entity::app_builds::Entity::find()
        .filter(entity::app_builds::Column::AppId.eq(app.id))
        .all(db)
        .await
        .expect("read the builds")
        .into_iter()
        .map(|build| build.id)
        .collect();
    builds.sort();
    let serving = crate::app_environments::serving(db, app.id).await;
    let mut environments: Vec<(String, Option<Uuid>, bool)> =
        entity::app_environments::Entity::find()
            .filter(entity::app_environments::Column::AppId.eq(app.id))
            .all(db)
            .await
            .expect("read the environments")
            .into_iter()
            .map(|row| (row.name, row.build_id, row.schedules_enabled))
            .collect();
    environments.sort();
    let oltp_mark = oxy_custom_apps_data::oltp_changes::status::mark(db, app.org_id, "production")
        .await
        .expect("read the change-stream mark");
    json!({
        "name": app.name, "slug": app.slug, "visibility": app.visibility, "status": app.status,
        "published": serving.production, "draft": serving.staging,
        "published_at": app.published_at.map(|at| at.to_rfc3339()),
        "require_second_person_to_promote": app.require_second_person_to_promote,
        "promotion_checks": app.promotion_checks,
        "builds": builds, "environments": environments,
        "oltp_mark": oltp_mark, "counts": row_counts(db).await,
    })
}

/// How many apps, publishers, publish tokens, notification sends, custom
/// domains and catalog listings there are.
async fn row_counts(db: &sea_orm::DatabaseConnection) -> Value {
    let apps = entity::apps::Entity::find().count(db).await.expect("apps");
    let publishers = entity::app_publishers::Entity::find()
        .count(db)
        .await
        .expect("publishers");
    let notification_sends = entity::notification_sends::Entity::find()
        .count(db)
        .await
        .expect("notification sends");
    let publish_tokens = entity::app_publish_tokens::Entity::find()
        .count(db)
        .await
        .expect("publish tokens");
    let custom_domains = entity::app_custom_domains::Entity::find()
        .count(db)
        .await
        .expect("custom domains");
    let catalog_listings = entity::catalog_apps::Entity::find()
        .count(db)
        .await
        .expect("catalog listings");
    json!({
        "apps": apps, "publishers": publishers, "publish_tokens": publish_tokens,
        "notification_sends": notification_sends, "custom_domains": custom_domains,
        "catalog_listings": catalog_listings,
    })
}

/// The cases are exactly the table: no row without a case, no case off it.
#[test]
fn the_cases_are_every_row_of_the_refused_writes_table() {
    let cases: BTreeSet<(&str, &str)> = fixed_state_writes()
        .iter()
        .map(|write| (write.method, write.path))
        .collect();
    let table: BTreeSet<(&str, &str)> = REFUSED_WRITES.iter().copied().collect();
    assert_eq!(cases, table);
    assert_eq!(cases.len(), fixed_state_writes().len(), "no case twice");
}

/// Promote, rollback, unpublish and delete — and every other write to an
/// app's production or staging state — refuse the token in the handler. With
/// only authentication in front, each answers `403 sandbox_token_refused` and
/// nothing moves. Then the same promote, by the minter's own session, goes
/// through: the refusal was the token's and nothing else's.
#[tokio::test]
async fn every_production_write_is_refused_with_no_allow_list_in_front() {
    let agent = agent().await;
    let before = fixed_state(&agent).await;
    let staging = crate::app_environments::serving(&agent.t.db, agent.app.id)
        .await
        .staging
        .expect("a staging build");
    let bearer = agent.bearer();

    for write in fixed_state_writes() {
        let what = format!("{} {}", write.method, write.path);
        let body = body_for(&agent, write.path, staging);
        let request = request(&write, body, &agent, ("authorization", &bearer));
        let (status, body) = sent(authenticated(write.handler), request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}: {body}");
        assert_eq!(body["code"], "sandbox_token_refused", "{what}");
        assert_eq!(body["error"], "sandbox_token_refused", "{what}");
        assert_eq!(fixed_state(&agent).await, before, "{what} changed nothing");
    }

    let promote = write(
        "POST",
        "/customer-apps/{id}/publish",
        post(admin::publish_app),
    );
    let request = request(&promote, None, &agent, ("cookie", &agent.cookie));
    let (status, body) = sent(authenticated(promote.handler), request).await;
    assert_eq!(status, StatusCode::OK, "the minter's session: {body}");
    assert_eq!(
        crate::app_environments::serving(&agent.t.db, agent.app.id)
            .await
            .production,
        Some(staging),
        "promoted by a person"
    );
}
