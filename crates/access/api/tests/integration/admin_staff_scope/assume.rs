//! `/assume/history` — the impersonation log, which names the tenant that was
//! entered. Moved with the handler from `oxy-app`'s
//! `tests/platform/admin_staff_scope/assume.rs` (admin split, 2026-11-20),
//! beside the audit log's cases it was split from (`audit_and_assume.rs`, and
//! `audit_and_explorer.rs` before that).

use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use chrono::{Duration, Utc};
use entity::admin_assume_sessions;
use oxy_api_admin::assume::{HistoryQuery, history};
use oxy_authz::AuthenticatedUser;
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use uuid::Uuid;

use super::fixture::{as_actor, reply, world};

fn uri(path: &'static str) -> OriginalUri {
    OriginalUri(Uri::from_static(path))
}

async fn assume_session(db: &DatabaseConnection, actor: &AuthenticatedUser, org: Uuid) -> String {
    let now = Utc::now().fixed_offset();
    let id = Uuid::new_v4();
    admin_assume_sessions::ActiveModel {
        id: ActiveValue::Set(id),
        actor_user_id: ActiveValue::Set(actor.id),
        actor_email: ActiveValue::Set(actor.email.clone().unwrap_or_default()),
        org_id: ActiveValue::Set(org),
        reason: ActiveValue::Set("staff-scope probe".into()),
        started_at: ActiveValue::Set(now - Duration::minutes(90)),
        expires_at: ActiveValue::Set(now - Duration::minutes(30)),
        ended_at: ActiveValue::Set(Some(now - Duration::minutes(60))),
        token_id: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed assume session");
    id.to_string()
}

/// The impersonation log names the org that was entered. Found by the audit of the
/// rest of the console, not by the review.
#[tokio::test]
async fn a_bounded_grant_reads_only_assume_sessions_into_its_own_orgs() {
    let w = world().await;
    let mine = assume_session(&w.db, &w.unbounded, w.org_a).await;
    let theirs = assume_session(&w.db, &w.unbounded, w.org_b).await;
    let query = || Query(HistoryQuery::default());

    let listed = reply(
        history(
            as_actor(&w.bounded),
            uri("/api/admin/assume/history"),
            query(),
        )
        .await,
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(
        listed.column(None, "id"),
        vec![mine.clone()],
        "a grant bounded to org A read who impersonated org B"
    );

    for (who, actor) in w.everything_readers() {
        let ids = reply(history(as_actor(actor), uri("/api/admin/assume/history"), query()).await)
            .await
            .column(None, "id");
        assert!(ids.contains(&mine) && ids.contains(&theirs), "{who}");
    }
}

/// A session that was ended early and one that ran out read differently: the
/// history row carries `ended_at` for the first and `null` for the second.
#[tokio::test]
async fn history_says_which_sessions_were_ended_early() {
    let w = world().await;
    let ended_early = assume_session(&w.db, &w.unbounded, w.org_a).await;
    let ran_out = Uuid::new_v4();
    let now = Utc::now().fixed_offset();
    admin_assume_sessions::ActiveModel {
        id: ActiveValue::Set(ran_out),
        actor_user_id: ActiveValue::Set(w.unbounded.id),
        actor_email: ActiveValue::Set(w.unbounded.email.clone().unwrap_or_default()),
        org_id: ActiveValue::Set(w.org_a),
        reason: ActiveValue::Set("ran out".into()),
        started_at: ActiveValue::Set(now - Duration::minutes(120)),
        expires_at: ActiveValue::Set(now - Duration::minutes(60)),
        ended_at: ActiveValue::Set(None),
        token_id: ActiveValue::Set(None),
    }
    .insert(&w.db)
    .await
    .expect("seed expired session");

    let listed = reply(
        history(
            as_actor(&w.unbounded),
            uri("/api/admin/assume/history"),
            Query(HistoryQuery::default()),
        )
        .await,
    )
    .await;
    let row = |id: &str| {
        listed
            .body
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not in the history"))
            .clone()
    };
    assert!(row(&ended_early)["ended_at"].is_string());
    assert!(row(&ran_out.to_string())["ended_at"].is_null());
}
