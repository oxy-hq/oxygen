//! Form analytics over the replay index: which forms people start and submit,
//! and for one form how each field is used: time spent, left blank, come back
//! to, and the field people last left before giving up.
//!
//! Read from the `field_*` and `submit_*` columns the recorder's `oxy-field`
//! and `oxy-form` events fill at ingest (`replay::forms` in
//! oxy-api-custom-apps). A field's value is never recorded, only whether it
//! held something.
//!
//! A visit a hidden page interrupted is written in segments, each after the
//! first marked `field_cont = 1`: they are one visit (their time adds up, the
//! last one says whether it was left blank), not a return to the field. A
//! submit is a DOM `submit` or the app's `formDone` (`form_done = 1`). A row
//! an older binary wrote has neither column filled, and reads as zeros
//! (`arrayResize`).

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::Deserialize;

use super::super::ClickHouseObservabilityStorage;
use super::super::custom_apps::{BindParams, escape_sql_literal};
use super::TABLE;
use crate::types::{FormFieldStats, FormQuery, FormSummary};

const MAX_FORMS: u32 = 50;
const MAX_FIELDS: u32 = 60;

#[derive(Debug, Deserialize, Row)]
struct FormRow {
    path: String,
    form: String,
    started: u64,
    submitted: u64,
    submit_signal: bool,
}

#[derive(Debug, Deserialize, Row)]
struct FieldRow {
    field: String,
    sessions: u64,
    median_ms: u64,
    left_blank: u64,
    refilled: u64,
    drop_offs: u64,
    reached_ms: u64,
}

/// The index rows in scope, one per chunk (a retried chunk wrote two).
fn chunks(query: &FormQuery) -> String {
    let env = if query.environment.is_empty() {
        "production"
    } else {
        &query.environment
    };
    format!(
        "(SELECT * FROM {TABLE} WHERE org_id = '{org}' AND app_id = '{app}' \
         AND environment = '{env}' AND timestamp >= now() - INTERVAL {hours} HOUR \
         ORDER BY timestamp DESC LIMIT 1 BY recording_id, seq)",
        org = escape_sql_literal(&query.org_id),
        app = escape_sql_literal(&query.app_id),
        env = escape_sql_literal(env),
        hours = query.hours.max(1),
    )
}

fn field_visits(query: &FormQuery, of_form: bool) -> String {
    let keep = if of_form {
        " WHERE fp = {path:String} AND ff = {form:String}"
    } else {
        ""
    };
    format!(
        "SELECT recording_id, fp, ff, fname, fms, ffilled, fat, fcont FROM {chunks} \
         ARRAY JOIN field_paths AS fp, field_forms AS ff, field_names AS fname, \
                    field_ms AS fms, field_filled AS ffilled, field_at AS fat, \
                    arrayResize(field_cont, length(field_paths), 0) AS fcont{keep}",
        chunks = chunks(query),
    )
}

fn submits(query: &FormQuery, of_form: bool) -> String {
    let keep = if of_form {
        " WHERE sp = {path:String} AND sf = {form:String}"
    } else {
        ""
    };
    format!(
        "SELECT recording_id, sp, sf FROM {chunks} \
         ARRAY JOIN submit_paths AS sp, submit_forms AS sf{keep}",
        chunks = chunks(query),
    )
}

/// Every form people touched, busiest first: sessions that focused one of
/// its fields, and how many of those submitted it. `submit_signal`: whether
/// anything on the screen was submitted over the window (any form, a DOM
/// submit or `formDone`). A screen with none cannot say who finished, so its
/// zero submits are not "nobody finished".
pub(super) fn forms_sql(query: &FormQuery) -> String {
    format!(
        "SELECT fp AS path, ff AS form, uniqExact(recording_id) AS started, \
         uniqExactIf(recording_id, (recording_id, fp, ff) IN (SELECT recording_id, sp, sf FROM ({submits}))) AS submitted, \
         fp IN (SELECT sp FROM ({submits})) AS submit_signal \
         FROM ({visits}) GROUP BY fp, ff ORDER BY started DESC LIMIT {MAX_FORMS}",
        visits = field_visits(query, false),
        submits = submits(query, false),
    )
}

/// One form's fields. Per session and field first (time summed, visits
/// counted, the state it was last left in, when it was first reached), then
/// across sessions. A segment that continues an interrupted visit is not a
/// visit of its own. A drop-off is a session that never submitted, counted on
/// the field it left last.
pub(super) fn fields_sql(query: &FormQuery) -> String {
    format!(
        "SELECT per.fname AS field, count() AS sessions, \
         toUInt64(quantileExact(0.5)(per.ms)) AS median_ms, \
         countIf(per.filled = 0) AS left_blank, \
         countIf(per.visits > 1) AS refilled, \
         countIf(last.fname = per.fname) AS drop_offs, \
         toUInt64(quantileExact(0.5)(greatest(per.first_at - start.at, 0))) AS reached_ms \
         FROM (\
           SELECT recording_id, fname, countIf(fcont = 0) AS visits, sum(fms) AS ms, \
           argMax(ffilled, fat) AS filled, min(fat) AS first_at \
           FROM ({visits}) GROUP BY recording_id, fname\
         ) AS per \
         INNER JOIN (SELECT recording_id, min(fat) AS at FROM ({visits}) GROUP BY recording_id) AS start \
           ON per.recording_id = start.recording_id \
         LEFT JOIN (\
           SELECT recording_id, argMax(fname, fat) AS fname FROM ({visits}) \
           WHERE recording_id NOT IN (SELECT recording_id FROM ({submits})) \
           GROUP BY recording_id\
         ) AS last ON per.recording_id = last.recording_id \
         GROUP BY per.fname ORDER BY reached_ms ASC, sessions DESC LIMIT {MAX_FIELDS}",
        visits = field_visits(query, true),
        submits = submits(query, true),
    )
}

pub(crate) async fn forms(
    storage: &ClickHouseObservabilityStorage,
    query: &FormQuery,
) -> Result<Vec<FormSummary>, OxyError> {
    let rows = storage
        .read_client()
        .query(&forms_sql(query))
        .fetch_all::<FormRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse form list failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|r| FormSummary {
            path: r.path,
            form: r.form,
            started: r.started,
            submitted: r.submitted,
            submit_signal: r.submit_signal,
        })
        .collect())
}

pub(crate) async fn fields(
    storage: &ClickHouseObservabilityStorage,
    query: &FormQuery,
) -> Result<Vec<FormFieldStats>, OxyError> {
    let rows = storage
        .read_client()
        .query(&fields_sql(query))
        .params(&[("path", query.path.as_str()), ("form", query.form.as_str())])
        .fetch_all::<FieldRow>()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse form fields failed: {e}")))?;
    Ok(rows
        .into_iter()
        .map(|r| FormFieldStats {
            field: r.field,
            sessions: r.sessions,
            median_ms: r.median_ms,
            left_blank: r.left_blank,
            refilled: r.refilled,
            drop_offs: r.drop_offs,
            reached_ms: r.reached_ms,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> FormQuery {
        FormQuery {
            org_id: "o".into(),
            app_id: "a'pp".into(),
            hours: 168,
            path: "/temps' OR 1=1".into(),
            form: "log".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_retried_chunk_counts_once_and_the_scope_is_escaped() {
        for sql in [forms_sql(&query()), fields_sql(&query())] {
            assert!(sql.contains("LIMIT 1 BY recording_id, seq"), "{sql}");
            assert!(sql.contains("app_id = 'a''pp'"), "{sql}");
            assert!(sql.contains("environment = 'production'"), "{sql}");
        }
    }

    #[test]
    fn one_forms_screen_and_name_are_bound_not_written() {
        let sql = fields_sql(&query());
        assert!(!sql.contains("OR 1=1"), "{sql}");
        assert!(sql.contains("fp = {path:String} AND ff = {form:String}"));
        assert!(sql.contains("sp = {path:String} AND sf = {form:String}"));
        // The form list is every form, so it binds nothing.
        assert!(!forms_sql(&query()).contains("{path:String}"));
    }

    #[test]
    fn a_drop_off_is_a_session_that_never_submitted_counted_on_its_last_field() {
        let sql = fields_sql(&query());
        assert!(sql.contains("argMax(fname, fat) AS fname"));
        assert!(sql.contains("recording_id NOT IN (SELECT recording_id FROM"));
        assert!(sql.contains("countIf(last.fname = per.fname) AS drop_offs"));
    }

    /// A screen says whether anything on it was submitted, so a form without
    /// a `<form>` reads "cannot tell", not "nobody finished" (#10).
    #[test]
    fn a_form_says_whether_its_screen_had_a_submit_signal() {
        let sql = forms_sql(&query());
        assert!(sql.contains("fp IN (SELECT sp FROM ("), "{sql}");
        assert!(sql.contains(") AS submit_signal FROM ("), "{sql}");
    }

    /// The segments of one interrupted visit are one visit; an older row
    /// without `field_cont` reads as all first segments (#41).
    #[test]
    fn a_visit_a_hidden_page_split_is_one_visit() {
        let sql = fields_sql(&query());
        assert!(
            sql.contains("arrayResize(field_cont, length(field_paths), 0) AS fcont"),
            "{sql}"
        );
        assert!(sql.contains("countIf(fcont = 0) AS visits"), "{sql}");
        assert!(sql.contains("argMax(ffilled, fat) AS filled"), "{sql}");
    }
}
