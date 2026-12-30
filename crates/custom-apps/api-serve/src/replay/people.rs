//! Who a recording is of, by name as well as by email: the session list's rows,
//! its people picker ([`super::facets`]), the recording the player opens (so
//! its title and a privacy delete's confirmation name the same person as the
//! row) and the live view's people.
//!
//! The index keeps a viewer's id and email. A frontline worker signs in with a
//! PIN and has no email, so two crew members read alike ("No email") wherever
//! only the email is shown, which matters most for a privacy delete of one of
//! them. Their account name lives in `users`, so a list or a picker is answered
//! after one read of `users.name` for the ids it returned. That read failing
//! leaves the names out, never the list.
//!
//! Names are shown to whoever can open Sessions: the app's admins, behind
//! `read::admin_gate`, who already see every recording these people made.

use std::collections::HashMap;

use axum::Json;
use axum::response::{IntoResponse, Response};
use entity::users;
use oxy_observability::{LiveReplay, ReplayFacet, ReplayFacets, ReplaySummary};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

use super::score::ReplaySummaryResponse;

/// A user id as the index spells it, and that account's name.
type Names = HashMap<String, String>;

/// The session list's answer: each row with its person's account name.
pub(super) async fn list_response(rows: Vec<ReplaySummary>) -> Response {
    let names = names_of(rows.iter().map(|r| r.user_id.as_str())).await;
    let replays = rows_named(rows, &names);
    Json(serde_json::json!({ "replays": replays })).into_response()
}

/// One recording's summary, named as its row in the list is.
pub(super) async fn one_named(row: ReplaySummary) -> ReplaySummaryResponse {
    let names = names_of(std::iter::once(row.user_id.as_str())).await;
    let name = names.get(&row.user_id).cloned().unwrap_or_default();
    ReplaySummaryResponse::named(row, name)
}

/// The live view's answer: who is in the app now, each with their account name.
pub(super) async fn live_response(rows: Vec<LiveReplay>) -> Response {
    let names = names_of(rows.iter().map(|r| r.user_id.as_str())).await;
    Json(serde_json::json!({ "live": live_json(rows, &names) })).into_response()
}

fn live_json(rows: Vec<LiveReplay>, names: &Names) -> Vec<serde_json::Value> {
    rows.into_iter()
        .map(|r| {
            serde_json::json!({
                "userName": names.get(&r.user_id).cloned().unwrap_or_default(),
                "recordingId": r.recording_id,
                "userId": r.user_id,
                "userEmail": r.user_email,
                "startedAt": r.started_at,
                "lastSeenAt": r.last_seen_at,
                "currentPath": r.current_path,
                "viewportWidth": r.viewport_width,
                // `null` while they are active; seconds since their last chunk
                // once they are idle (`oxy_observability::LiveReplay`).
                "idleSeconds": r.idle_secs,
            })
        })
        .collect()
}

/// The pickers' answer: a person is labelled by email, else by account name.
pub(super) async fn facets_response(facets: ReplayFacets) -> Response {
    let names = names_of(facets.people.iter().map(|p| p.value.as_str())).await;
    Json(facets_json(facets, &names)).into_response()
}

fn rows_named(rows: Vec<ReplaySummary>, names: &Names) -> Vec<ReplaySummaryResponse> {
    rows.into_iter()
        .map(|row| {
            let name = names.get(&row.user_id).cloned().unwrap_or_default();
            ReplaySummaryResponse::named(row, name)
        })
        .collect()
}

fn facets_json(f: ReplayFacets, names: &Names) -> serde_json::Value {
    let people: Vec<ReplayFacet> = f
        .people
        .into_iter()
        .map(|p| ReplayFacet {
            label: label_of(&p.label, names.get(&p.value).map(String::as_str)),
            ..p
        })
        .collect();
    serde_json::json!({
        "people": json_of(people),
        "screens": json_of(f.screens),
        "devices": json_of(f.devices),
        "versions": json_of(f.versions),
        "tags": json_of(f.tags),
    })
}

fn json_of(facets: Vec<ReplayFacet>) -> Vec<serde_json::Value> {
    facets
        .into_iter()
        .map(|f| serde_json::json!({ "value": f.value, "label": f.label, "sessions": f.sessions }))
        .collect()
}

/// How a person reads in a picker: their email, else their account name, else
/// nothing (the console then shows the start of their id).
fn label_of(email: &str, name: Option<&str>) -> String {
    if email.is_empty() {
        name.unwrap_or_default().to_string()
    } else {
        email.to_string()
    }
}

/// The account names of `ids` (as the index spells them). One read; an id that
/// is not a user's, or a read that fails, has no name.
async fn names_of<'a>(ids: impl Iterator<Item = &'a str>) -> Names {
    let mut wanted: Vec<Uuid> = ids.filter_map(|id| Uuid::parse_str(id).ok()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return Names::new();
    }
    match read_names(wanted).await {
        Ok(names) => names,
        Err(e) => {
            tracing::warn!("session list: account names not read: {e}");
            Names::new()
        }
    }
}

async fn read_names(ids: Vec<Uuid>) -> Result<Names, String> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| e.to_string())?;
    let rows: Vec<(Uuid, String)> = users::Entity::find()
        .select_only()
        .column(users::Column::Id)
        .column(users::Column::Name)
        .filter(users::Column::Id.is_in(ids))
        .into_tuple()
        .all(&db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| (id.to_string(), name.trim().to_string()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const JADEE: &str = "15f05943-0c5d-4edf-b74b-c2a52f86bfdc";
    const NATHANIEL: &str = "8c3fd0f2-5b0c-4a50-9a45-0bd9f7a1d1e4";

    fn names() -> Names {
        [
            (JADEE.to_string(), "Jadee Magana".to_string()),
            (NATHANIEL.to_string(), "Nathaniel de la Torre".to_string()),
        ]
        .into_iter()
        .collect()
    }

    /// Production's picker showed two PIN workers as "No email · 5" twice:
    /// each now reads as their name, and a person with an email still reads
    /// as their email.
    #[test]
    fn a_person_without_an_email_is_labelled_by_name() {
        let person = |value: &str, label: &str| ReplayFacet {
            value: value.into(),
            label: label.into(),
            sessions: 5,
        };
        let facets = ReplayFacets {
            people: vec![
                person(JADEE, ""),
                person(NATHANIEL, ""),
                person("0b7e0000-0000-4000-8000-000000000001", "mars@oxy.tech"),
                person("0b7e0000-0000-4000-8000-000000000002", ""),
            ],
            ..Default::default()
        };
        let json = facets_json(facets, &names());
        let labels: Vec<&str> = json["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            ["Jadee Magana", "Nathaniel de la Torre", "mars@oxy.tech", ""]
        );
        assert_eq!(json["people"][0]["value"], JADEE);
        assert_eq!(json["people"][0]["sessions"], 5);
    }

    #[test]
    fn a_row_carries_its_persons_name_or_an_empty_one() {
        let row = |user_id: &str| ReplaySummary {
            user_id: user_id.into(),
            ..Default::default()
        };
        let rows = rows_named(vec![row(JADEE), row("not-a-user")], &names());
        let json = serde_json::to_value(rows).unwrap();
        assert_eq!(json[0]["userName"], "Jadee Magana");
        assert_eq!(json[1]["userName"], "");
    }

    /// The live view names a PIN worker as the list does (#12).
    #[test]
    fn a_live_row_carries_its_persons_name() {
        let live = |user_id: &str| LiveReplay {
            recording_id: format!("rec-{user_id}"),
            user_id: user_id.into(),
            user_email: String::new(),
            started_at: String::new(),
            last_seen_at: String::new(),
            current_path: "/checklists".into(),
            viewport_width: 390,
            idle_secs: None,
        };
        let json = live_json(vec![live(JADEE), live("not-a-user")], &names());
        assert_eq!(json[0]["userName"], "Jadee Magana");
        assert_eq!(json[0]["userId"], JADEE);
        assert_eq!(json[0]["currentPath"], "/checklists");
        assert_eq!(json[1]["userName"], "");
    }

    /// The console says "Idle 4 min" from `idleSeconds`, and counts a row
    /// whose `idleSeconds` is `null` as active.
    #[test]
    fn a_live_row_says_whether_its_person_is_idle_and_for_how_long() {
        let row = |idle_secs| LiveReplay {
            recording_id: "rec".into(),
            user_id: "u".into(),
            user_email: String::new(),
            started_at: String::new(),
            last_seen_at: String::new(),
            current_path: "/".into(),
            viewport_width: 390,
            idle_secs,
        };
        let json = live_json(vec![row(None), row(Some(240))], &names());
        assert!(json[0]["idleSeconds"].is_null(), "{}", json[0]);
        assert_eq!(json[1]["idleSeconds"], 240);
    }

    #[test]
    fn the_label_rule_is_email_then_name() {
        assert_eq!(label_of("a@b.c", Some("Ann")), "a@b.c");
        assert_eq!(label_of("", Some("Ann")), "Ann");
        assert_eq!(label_of("", None), "");
    }
}
