//! Model-written session insights (`custom_app_insight_notes`): a session's
//! notes, a window's digest, an answer to an admin's question. One row per
//! note, 30 days, beside the recordings they describe.

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::{Deserialize, Serialize};

use super::ClickHouseObservabilityStorage;
use super::custom_apps::{BindParams, bound_equals, escape_sql_literal};
use super::replays::WAIT_FOR_DELETE;
use crate::session_insights::InsightNoteQuery;
use crate::types::{InsightNote, InsightNoteRecord};

pub const TABLE: &str = "custom_app_insight_notes";

#[derive(Debug, Serialize, Row)]
struct NoteInsertRow {
    timestamp: i64,
    org_id: String,
    app_id: String,
    environment: String,
    kind: String,
    subject: String,
    model: String,
    status: String,
    body: String,
}

#[derive(Debug, Deserialize, Row)]
struct NoteRow {
    kind: String,
    subject: String,
    created_at: String,
    model: String,
    status: String,
    body: String,
}

#[derive(Debug, Deserialize, Row)]
struct RecentRow {
    org_id: String,
    app_id: String,
    environment: String,
}

/// A note is read by a person; past this it is a model that did not stop.
const MAX_BODY_BYTES: usize = 32 * 1024;

pub(super) async fn insert(
    storage: &ClickHouseObservabilityStorage,
    note: InsightNoteRecord,
) -> Result<(), OxyError> {
    let mut insert = storage
        .client()
        .insert::<NoteInsertRow>(TABLE)
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;
    let mut body = note.body;
    if body.len() > MAX_BODY_BYTES {
        body = serde_json::json!({ "reason": "the note was too long to keep" }).to_string();
    }
    insert
        .write(&NoteInsertRow {
            timestamp: note.timestamp_ms,
            org_id: note.org_id,
            app_id: note.app_id,
            environment: note.environment,
            kind: note.kind,
            subject: note.subject,
            model: note.model,
            status: note.status,
            body,
        })
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} write failed: {e}")))?;
    insert
        .end()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse {TABLE} insert failed: {e}")))
}

/// One kind's notes, newest first: of one subject (`key`), or of those whose
/// subject ends with `subject_suffix` (a digest's window length), or any.
/// Both are bound by [`notes_params`].
pub(super) fn notes_sql(query: &InsightNoteQuery<'_>) -> String {
    let env = if query.environment.is_empty() {
        "production"
    } else {
        query.environment
    };
    format!(
        "SELECT kind, subject, {created} AS created_at, model, status, body FROM {TABLE} \
         WHERE org_id = '{org}' AND app_id = '{app}' AND environment = '{env}' \
         AND kind = '{kind}'{key}{suffix} \
         ORDER BY timestamp DESC LIMIT {limit}",
        created = super::iso_utc("timestamp"),
        org = escape_sql_literal(query.app.org_id),
        app = escape_sql_literal(query.app.app_id),
        env = escape_sql_literal(env),
        kind = escape_sql_literal(query.kind),
        key = if query.key.is_empty() {
            String::new()
        } else {
            bound_equals("subject")
        },
        suffix = if query.subject_suffix.is_some() {
            " AND endsWith(subject, {subject_suffix:String})"
        } else {
            ""
        },
        limit = query.limit.max(1),
    )
}

/// The values [`notes_sql`] names as placeholders.
fn notes_params<'q>(query: &'q InsightNoteQuery<'_>) -> Vec<(&'static str, &'q str)> {
    let key = (!query.key.is_empty()).then_some(("subject", query.key));
    let suffix = query
        .subject_suffix
        .as_deref()
        .map(|s| ("subject_suffix", s));
    key.into_iter().chain(suffix).collect()
}

pub(super) async fn notes(
    storage: &ClickHouseObservabilityStorage,
    query: &InsightNoteQuery<'_>,
) -> Result<Vec<InsightNote>, OxyError> {
    let rows = storage
        .read_client()
        .query(&notes_sql(query))
        .params(&notes_params(query))
        .fetch_all::<NoteRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insight notes failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|r| InsightNote {
            kind: r.kind,
            subject: r.subject,
            created_at: r.created_at,
            model: r.model,
            status: r.status,
            body: r.body,
        })
        .collect())
}

/// Every app environment that recorded a session in the last `hours`.
pub(super) async fn recent_apps(
    storage: &ClickHouseObservabilityStorage,
    hours: u32,
) -> Result<Vec<(String, String, String)>, OxyError> {
    let sql = format!(
        "SELECT DISTINCT org_id, app_id, environment FROM {} \
         WHERE timestamp >= now() - INTERVAL {} HOUR LIMIT 10000",
        super::replays::TABLE,
        hours.max(1)
    );
    let rows = storage
        .read_client()
        .query(&sql)
        .fetch_all::<RecentRow>()
        .await
        .map_err(|e| {
            OxyError::RuntimeError(format!("ClickHouse recent replay apps failed: {e}"))
        })?;
    Ok(rows
        .into_iter()
        .map(|r| (r.org_id, r.app_id, r.environment))
        .collect())
}

/// The notes that describe any of `recording_ids` (valid UUIDs, which is what
/// makes interpolating them safe): each one's own session notes, and every
/// digest or answer that cites one. `arrayExists` rather than `multiSearchAny`,
/// which takes at most 255 needles: a daily user has more recordings than that
/// in 30 days. Answers once they are gone (`WAIT_FOR_DELETE`). `None` when
/// there are none.
pub(super) fn delete_for_recordings_sql(
    org_id: &str,
    app_id: &str,
    recording_ids: &[String],
) -> Option<String> {
    let ids: Vec<String> = recording_ids
        .iter()
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(|id| format!("'{}'", escape_sql_literal(id)))
        .collect();
    if ids.is_empty() {
        return None;
    }
    let list = ids.join(", ");
    Some(format!(
        "DELETE FROM {TABLE} WHERE org_id = '{org}' AND app_id = '{app}' \
         AND ((kind = 'session' AND subject IN ({list})) \
           OR (kind != 'session' AND arrayExists(id -> position(body, id) > 0, [{list}]))){WAIT_FOR_DELETE}",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
    ))
}

pub(super) async fn delete_for_recordings(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    recording_ids: &[String],
) -> Result<(), OxyError> {
    let Some(sql) = delete_for_recordings_sql(org_id, app_id, recording_ids) else {
        return Ok(());
    };
    storage
        .client()
        .query(&sql)
        .execute()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insight note delete failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_bound_and_the_latest_comes_first() {
        use crate::session_insights::AppKey;
        let app = AppKey {
            org_id: "o",
            app_id: "a",
        };
        let q = |environment, kind, key, limit| InsightNoteQuery {
            app,
            environment,
            kind,
            key,
            limit,
            subject_suffix: None,
        };
        let sql = notes_sql(&q("", "session", "r1", 1));
        assert!(sql.contains("subject = {subject:String}"));
        assert!(sql.contains("environment = 'production'"));
        assert!(sql.ends_with("ORDER BY timestamp DESC LIMIT 1"));
        assert!(!notes_sql(&q("staging", "digest", "", 5)).contains("{subject"));
        assert_eq!(
            notes_params(&q("", "session", "r1", 1)),
            [("subject", "r1")]
        );
        assert!(notes_params(&q("", "digest", "", 5)).is_empty());
    }

    /// A window's digests are read by their length, bound: eleven newer
    /// 24-hour digests do not push the 30-day one out of the limit (#36).
    #[test]
    fn a_windows_digests_are_read_by_their_length_bound() {
        use crate::session_insights::AppKey;
        let query = InsightNoteQuery {
            app: AppKey {
                org_id: "o",
                app_id: "a",
            },
            environment: "",
            kind: "digest",
            key: "",
            limit: 10,
            subject_suffix: Some("-720h' OR 1=1".into()),
        };
        let sql = notes_sql(&query);
        assert!(
            sql.contains("AND endsWith(subject, {subject_suffix:String}) ORDER BY"),
            "{sql}"
        );
        assert!(!sql.contains("OR 1=1"), "{sql}");
        assert_eq!(notes_params(&query), [("subject_suffix", "-720h' OR 1=1")]);
    }

    /// A privacy delete takes each recording's notes and every digest or
    /// answer citing one; anything that is not a UUID never reaches the SQL.
    #[test]
    fn notes_citing_a_deleted_recording_go_with_it() {
        let id = "0b7a1c2e-5d3f-4a6b-8c9d-0e1f2a3b4c5d".to_string();
        let sql = delete_for_recordings_sql("o", "a", &[id.clone(), "x' OR 1=1".into()])
            .expect("one valid id");
        assert!(sql.contains(&format!("subject IN ('{id}')")), "{sql}");
        assert!(
            sql.contains(&format!(
                "arrayExists(id -> position(body, id) > 0, ['{id}'])"
            )),
            "{sql}"
        );
        assert!(
            !sql.contains("multiSearchAny"),
            "255 needles at most: {sql}"
        );
        assert!(!sql.contains("OR 1=1"), "{sql}");
        assert!(
            sql.starts_with(&format!("DELETE FROM {TABLE} WHERE ")),
            "{sql}"
        );
        assert!(
            sql.ends_with(" SETTINGS lightweight_deletes_sync = 2"),
            "{sql}"
        );
        assert!(delete_for_recordings_sql("o", "a", &["nope".into()]).is_none());
    }
}
