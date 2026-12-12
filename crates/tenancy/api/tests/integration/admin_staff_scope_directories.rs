//! The staff console's org and workspace directories (`/admin/orgs-meta`,
//! `/admin/workspaces-meta`) under a bounded grant. Moved from `oxy-app`'s
//! `tests/platform/admin_staff_scope/directories.rs` with the handlers; the
//! fixture is that suite's, included by path so the two cannot drift.

use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use oxy_api_tenancy::admin::directories::org_directory_summary;
use oxy_api_tenancy::admin::orgs::{ListMetaQuery, list_orgs_meta};
use oxy_api_tenancy::admin::workspaces::{ListWorkspacesQuery, list_workspaces};
use oxy_authz::AuthenticatedUser;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

#[path = "../../../../tooling/test-utils/harness/admin_staff_scope_fixture.rs"]
#[allow(dead_code)]
pub(crate) mod fixture;
use fixture::{Reply, as_actor, reply, scope_of, world};

fn uri(path: &'static str) -> OriginalUri {
    OriginalUri(Uri::from_static(path))
}

async fn orgs_as(
    db: &DatabaseConnection,
    actor: &AuthenticatedUser,
    page_size: Option<u64>,
) -> Reply {
    reply(
        list_orgs_meta(
            as_actor(actor),
            scope_of(db, actor).await,
            uri("/api/admin/orgs-meta"),
            Query(ListMetaQuery {
                page_size,
                ..Default::default()
            }),
        )
        .await,
    )
    .await
}

async fn workspaces_as(
    db: &DatabaseConnection,
    actor: &AuthenticatedUser,
    org_id: Option<Uuid>,
) -> Reply {
    reply(
        list_workspaces(
            scope_of(db, actor).await,
            uri("/api/admin/workspaces-meta"),
            Query(ListWorkspacesQuery {
                search: None,
                status: None,
                org_id,
                page: None,
                page_size: None,
            }),
        )
        .await,
    )
    .await
}

async fn summary_as(db: &DatabaseConnection, actor: &AuthenticatedUser, q: ListMetaQuery) -> Reply {
    reply(org_directory_summary(as_actor(actor), scope_of(db, actor).await, Query(q)).await).await
}

/// The directory's counts are scoped like the list, and `matching` counts what the
/// list returns for the same narrowing — the browser's "N of M" divides by it, so a
/// count that saw orgs the list hides would tell a bounded grant they exist.
#[tokio::test]
async fn the_directory_summary_counts_only_what_the_caller_may_list() {
    let w = world().await;

    let bounded = summary_as(&w.db, &w.bounded, ListMetaQuery::default()).await;
    assert_eq!(bounded.status, StatusCode::OK, "{}", bounded.body);
    let customers = bounded.body["customers"].as_i64().expect("customers");
    let matching = bounded.body["matching"].as_u64().expect("matching");
    assert_eq!(
        matching, 1,
        "the bounded grant lists one org: {}",
        bounded.body
    );
    assert!(
        customers + bounded.body["partners"].as_i64().unwrap_or(0) <= 1,
        "{}",
        bounded.body
    );

    // The unbounded grant sees at least both orgs, and a search narrows `matching` the
    // way it narrows the list.
    let all = summary_as(&w.db, &w.unbounded, ListMetaQuery::default()).await;
    assert!(
        all.body["matching"].as_u64().unwrap_or(0) >= 2,
        "{}",
        all.body
    );
    let listed = orgs_as(&w.db, &w.unbounded, Some(200)).await;
    let none = summary_as(
        &w.db,
        &w.unbounded,
        ListMetaQuery {
            search: Some(format!("no-such-org-{}", Uuid::new_v4())),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(none.body["matching"].as_u64(), Some(0), "{}", none.body);
    assert!(!listed.column(None, "id").is_empty());
}

/// The directory that undid the 404 policy: every by-id route on these routers
/// already refused an out-of-scope org, and the listing named all of them.
#[tokio::test]
async fn a_bounded_grant_lists_only_its_own_orgs_and_their_workspaces() {
    let w = world().await;

    let orgs = orgs_as(&w.db, &w.bounded, None).await;
    assert_eq!(orgs.status, StatusCode::OK);
    assert_eq!(orgs.column(None, "id"), vec![w.org_a.to_string()]);
    // Org A sorts first by name, so a page of one shows it either way — what the
    // scope must change is whether the response claims a second page.
    let first = orgs_as(&w.db, &w.bounded, Some(1)).await;
    assert_eq!(first.column(None, "id"), vec![w.org_a.to_string()]);
    assert!(
        !first.has_next(),
        "`rel=\"next\"` tells a bounded grant another org exists"
    );

    let workspaces = workspaces_as(&w.db, &w.bounded, None).await;
    assert_eq!(workspaces.status, StatusCode::OK);
    assert_eq!(
        workspaces.column(None, "id"),
        vec![w.ws_a.to_string()],
        "org B's workspace, or the org-less one, is listed"
    );
    assert!(
        workspaces_as(&w.db, &w.bounded, Some(w.org_b))
            .await
            .column(None, "id")
            .is_empty(),
        "`?org_id=<org B>` listed org B's workspaces"
    );

    for (who, actor) in w.everything_readers() {
        let orgs = orgs_as(&w.db, actor, None).await.column(None, "id");
        assert!(orgs.contains(&w.org_a.to_string()) && orgs.contains(&w.org_b.to_string()));
        let workspaces = workspaces_as(&w.db, actor, None).await.column(None, "id");
        for ws in [w.ws_a, w.ws_b, w.ws_orphan] {
            assert!(workspaces.contains(&ws.to_string()), "{who} lost {ws}");
        }
    }
}
