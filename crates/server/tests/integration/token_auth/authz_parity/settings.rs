//! The org's own settings for the people and apps around the crew: the member
//! list and its writes, team membership, and an app's access settings (the
//! per-app scope: org-wide, or restricted to teams and members).
//!
//! Every write here either restates what is already true (an app's access
//! written back as seeded, a member re-roled to the role they hold) or lands
//! on a row of the asking persona's own ([`Persona::target`]), so no answer
//! depends on who asked before.

use serde_json::{Value, json};

use super::seed::{
    APP_DIRECT, APP_ORG, APP_TEAM, ORG, OTHER_ORG, PERSONAS, Persona, SCRATCH_TEAM, T_MEMBER,
    T_REMOVED, TEAM,
};
use super::{Snapshot, World, http_callers, put, send, status};

/// `APP_DIRECT`'s grants exactly as seeded, so writing them back moves no
/// later decision.
fn direct_grants() -> Value {
    let grants: Vec<Value> = PERSONAS
        .iter()
        .flat_map(|p| {
            p.grants
                .iter()
                .filter(|(app, _)| app.id == APP_DIRECT.id)
                .map(|(_, role)| json!({ "kind": "user", "id": p.user_id(), "role": role }))
        })
        .collect();
    Value::Array(grants)
}

pub(super) async fn cells(world: &World, snap: &mut Snapshot) {
    for who in http_callers() {
        // The anonymous caller has no row of its own and is refused before
        // any row is read, so it names the first persona's.
        let mine = PERSONAS
            .iter()
            .find(|p| p.key == who)
            .unwrap_or(&PERSONAS[0]);
        for (action, method, uri, body) in requests(mine) {
            let (code, _) = send(&world.flat, method, &uri, &world.headers(who), body).await;
            put(snap, "settings", who, action, status(code));
        }
    }
}

type Req = (&'static str, &'static str, String, Option<Value>);

fn requests(mine: &Persona) -> Vec<Req> {
    let org = format!("/orgs/{ORG}");
    let target = mine.target(T_MEMBER);
    vec![
        ("GET org", "GET", org.clone(), None),
        ("GET members", "GET", format!("{org}/members"), None),
        (
            "PATCH member role (unchanged)",
            "PATCH",
            format!("{org}/members/{target}"),
            Some(json!({ "role": "member" })),
        ),
        (
            "DELETE member",
            "DELETE",
            format!("{org}/members/{}", mine.target(T_REMOVED)),
            None,
        ),
        (
            "POST team member",
            "POST",
            format!("{org}/teams/{SCRATCH_TEAM}/members"),
            Some(json!({ "user_id": target })),
        ),
        (
            "DELETE team member",
            "DELETE",
            format!("{org}/teams/{SCRATCH_TEAM}/members/{target}"),
            None,
        ),
        ("GET teams", "GET", format!("{org}/teams"), None),
        ("GET apps", "GET", format!("{org}/apps"), None),
        (
            "GET store-ops access",
            "GET",
            format!("{org}/apps/{}/access", APP_ORG.id),
            None,
        ),
        (
            "PUT team-restricted access (unchanged)",
            "PUT",
            format!("{org}/apps/{}/access", APP_TEAM.id),
            Some(json!({
                "visibility": "members",
                "grants": [{ "kind": "team", "id": TEAM, "role": "member" }],
            })),
        ),
        (
            "PUT member-restricted access (unchanged)",
            "PUT",
            format!("{org}/apps/{}/access", APP_DIRECT.id),
            Some(json!({ "visibility": "members", "grants": direct_grants() })),
        ),
        (
            "GET other org members",
            "GET",
            format!("/orgs/{OTHER_ORG}/members"),
            None,
        ),
    ]
}
