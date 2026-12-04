//! `GET /admin/audit` — the platform audit log, which carries a tenant's own
//! trail. Moved with the handlers from `oxy-app`'s
//! `tests/platform/admin_staff_scope/audit_and_assume.rs` (admin split,
//! 2026-11-20); the `/assume/history` half followed on the same day, as
//! `assume.rs` beside this file.

use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use oxy_api_admin::audit::{AuditQuery, list_audit};
use oxy_app_core::audit::{self, ActorType, AuditEntry};
use oxy_auth::types::AuthenticatedUser;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::fixture::{Reply, reply, scope_of, world};

fn uri(path: &'static str) -> OriginalUri {
    OriginalUri(Uri::from_static(path))
}

async fn audit_event(db: &DatabaseConnection, org: Option<Uuid>, label: &str) -> String {
    let mut entry =
        AuditEntry::new("someone@tenant.test", "staff_scope.probe").target("probe", label, label);
    if let Some(org) = org {
        entry = entry.org(org);
    }
    audit::record(db, entry)
        .await
        .expect("record audit event")
        .to_string()
}

async fn audit_as(
    db: &DatabaseConnection,
    actor: &AuthenticatedUser,
    org_id: Option<Uuid>,
    limit: Option<u64>,
) -> Reply {
    reply(
        list_audit(
            scope_of(db, actor).await,
            uri("/api/admin/audit"),
            Query(AuditQuery {
                action: Some("staff_scope.probe".into()),
                actor: None,
                org_id,
                outcome: None,
                q: None,
                token_id: None,
                exclude_system: None,
                since: None,
                until: None,
                limit,
                offset: None,
            }),
        )
        .await,
    )
    .await
}

/// The finding, on `list_audit`: a grant bounded to org A read org B's audit rows,
/// and the platform-level ones.
#[tokio::test]
async fn a_bounded_grant_reads_only_its_own_orgs_audit_events() {
    let w = world().await;
    let mine = audit_event(&w.db, Some(w.org_a), "a-1").await;
    let theirs = audit_event(&w.db, Some(w.org_b), "b-1").await;
    let platform = audit_event(&w.db, None, "platform-1").await;

    let listed = audit_as(&w.db, &w.bounded, None, None).await;
    assert_eq!(listed.status, StatusCode::OK);
    let ids = listed.column(None, "id");
    assert_eq!(ids, vec![mine], "exactly org A's event, nothing else");
    assert!(!ids.contains(&theirs), "org B's audit row leaked");
    assert!(
        !ids.contains(&platform),
        "a platform-level audit row leaked"
    );

    // Asking for the other org by id is the same question with a filter on it.
    let asked = audit_as(&w.db, &w.bounded, Some(w.org_b), None).await;
    assert_eq!(asked.status, StatusCode::OK);
    assert!(
        asked.column(None, "id").is_empty(),
        "`?org_id=<org B>` returned org B's trail to a grant bounded to org A"
    );
}

/// Filtered IN the query, before the paging — not trimmed out of a fetched page.
/// Org B's events are newer than org A's, so a post-filter would hand back an empty
/// first page with a `rel="next"`; the fix has to return a full page of A's.
#[tokio::test]
async fn a_bounded_grants_audit_pages_are_full_and_do_not_count_other_tenants() {
    let w = world().await;
    let mut mine = Vec::new();
    for i in 0..3 {
        mine.push(audit_event(&w.db, Some(w.org_a), &format!("a-{i}")).await);
    }
    for i in 0..4 {
        audit_event(&w.db, Some(w.org_b), &format!("b-{i}")).await;
    }

    let first = audit_as(&w.db, &w.bounded, None, Some(2)).await;
    let ids = first.column(None, "id");
    assert_eq!(
        ids.len(),
        2,
        "a short page: the scope was applied after LIMIT"
    );
    assert!(ids.iter().all(|id| mine.contains(id)));
    assert!(first.has_next(), "three of org A's events, two shown");

    let all = audit_as(&w.db, &w.bounded, None, Some(3)).await;
    assert_eq!(all.column(None, "id").len(), 3);
    assert!(
        !all.has_next(),
        "`rel=\"next\"` counted org B's events: the page claims more than the caller may see"
    );
}

/// Control: nothing changes for a grant that is not bounded.
#[tokio::test]
async fn unbounded_staff_read_every_audit_event_including_platform_level() {
    let w = world().await;
    let a = audit_event(&w.db, Some(w.org_a), "a-1").await;
    let b = audit_event(&w.db, Some(w.org_b), "b-1").await;
    let platform = audit_event(&w.db, None, "platform-1").await;

    for (who, actor) in w.everything_readers() {
        let ids = audit_as(&w.db, actor, None, None).await.column(None, "id");
        for id in [&a, &b, &platform] {
            assert!(ids.contains(id), "{who} no longer reads audit event {id}");
        }
        assert_eq!(ids.len(), 3, "{who}");
    }
}

/// The console's default view: what people did. A system row (an app's per-minute
/// `app.oltp.write`) is left out on `exclude_system`, `since`/`until` bound the window,
/// and every row names its org so the Scope column can say which tenant.
#[tokio::test]
async fn the_log_hides_system_rows_on_request_bounds_by_date_and_names_the_org() {
    let w = world().await;
    let human = audit_event(&w.db, Some(w.org_a), "human").await;
    let mut entry = AuditEntry::new("system:app:orders", "staff_scope.probe")
        .org(w.org_a)
        .target("probe", "system", "system");
    entry.actor_type = ActorType::System;
    let system = audit::record(&w.db, entry)
        .await
        .expect("record system event")
        .to_string();

    let list = |exclude_system, since, until| {
        let unbounded = w.unbounded.clone();
        let db = w.db.clone();
        async move {
            reply(
                list_audit(
                    scope_of(&db, &unbounded).await,
                    uri("/api/admin/audit"),
                    Query(AuditQuery {
                        action: Some("staff_scope.probe".into()),
                        actor: None,
                        org_id: None,
                        outcome: None,
                        q: None,
                        token_id: None,
                        exclude_system,
                        since,
                        until,
                        limit: None,
                        offset: None,
                    }),
                )
                .await,
            )
            .await
        }
    };

    let everything = list(None, None, None).await;
    assert_eq!(
        everything.column(None, "id"),
        vec![system.clone(), human.clone()]
    );

    let people = list(Some(true), None, None).await;
    assert_eq!(people.column(None, "id"), vec![human.clone()]);
    let org_name = people.column(None, "org_name");
    assert!(
        org_name[0].starts_with("Scope "),
        "the row names its org: {org_name:?}"
    );

    let hour = chrono::Duration::hours(1);
    let now = chrono::Utc::now();
    assert_eq!(
        list(None, Some(now - hour), Some(now + hour))
            .await
            .column(None, "id")
            .len(),
        2,
        "both rows are inside the last hour"
    );
    assert!(
        list(None, Some(now + hour), None)
            .await
            .column(None, "id")
            .is_empty(),
        "nothing is newer than an hour from now"
    );
    assert!(
        list(None, None, Some(now - hour))
            .await
            .column(None, "id")
            .is_empty(),
        "nothing is older than an hour ago"
    );
}
