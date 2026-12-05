//! The authorization parity snapshot: every decision the crew and store-ops
//! flows hit, for every standing a request can arrive with, pinned in one
//! golden file.
//!
//! Why a snapshot: the decisions are `existing_allow && allows(..)`, and a
//! refactor that moves either half (the enforcer opening its own database,
//! the port's role vocabulary changing type) is supposed to move no answer.
//! A unit differential tests one ring against its oracle; this seeds the real
//! rows and asks the real doors, so a changed answer anywhere on these paths
//! shows up as a named cell: `section | persona | action`.
//!
//! What it asks:
//! - **crew**: the `/orgs/{org}/frontline/*` routes (enrol, suspend and
//!   reinstate, re-PIN, a worker's apps, kiosk create/rename/re-link/revoke),
//!   over the served flat tree and its auth stack.
//! - **kiosk**: PIN sign-in on an enrolled kiosk and its refusals elsewhere,
//!   the kiosk probe, and binding.
//! - **settings**: org members, teams and an app's access settings.
//! - **store_ops**: the custom-app gate (`user_can_access_app`), the
//!   `ctx.user.appRole` resolution, `ctx.user.reach` over places, and the
//!   workspace role a Function's queries run under (`resolve_effective_role`,
//!   which `FunctionQueryExecutor::resolve_caller_role` calls), for an app in
//!   each audience shape: org-wide, restricted by a direct grant, restricted by
//!   a team grant, and a draft.
//! - **documents**: the read standing document libraries decide on.
//! - **ladder**: the workspace role the middleware derives, the org role
//!   crossed with a `workspace_members` override, under a session and under a
//!   token at each ceiling.
//!
//! **Updating it.** A change that moves a decision on purpose re-blesses the
//! golden in the same PR, so the review sees which cells moved:
//! `AUTHZ_PARITY_BLESS=1 cargo nextest run -p oxy-server --test integration -E 'test(authz_parity)'`.
//! On a mismatch the test prints every differing cell and the whole actual
//! snapshot between `AUTHZ_PARITY_ACTUAL_BEGIN` / `_END`.

mod crew;
mod documents;
mod ladder;
mod seed;
mod settings;
mod store_ops;

use std::collections::{BTreeMap, BTreeSet};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use sea_orm::{DatabaseConnection, EntityTrait};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::stack::flat_api;
use crate::common::{self, Schema};
use seed::PERSONAS;

pub(super) type Snapshot = BTreeMap<String, String>;

/// What every section reads: the database, a session per persona, and the
/// served flat tree.
pub(super) struct World {
    pub db: DatabaseConnection,
    /// `persona key -> Cookie header`. Absent for a persona whose session
    /// could not be minted (recorded under `session`).
    pub cookies: BTreeMap<&'static str, String>,
    pub flat: Router,
}

/// The persona keys an HTTP section asks as: every seeded one, then nobody.
pub(super) fn http_callers() -> impl Iterator<Item = &'static str> {
    PERSONAS
        .iter()
        .map(|p| p.key)
        .chain(std::iter::once(ANONYMOUS))
}

pub(super) const ANONYMOUS: &str = "anonymous";

impl World {
    pub(super) fn headers(&self, who: &str) -> Vec<(&'static str, String)> {
        match self.cookies.get(who) {
            Some(cookie) => vec![("cookie", cookie.clone())],
            None => Vec::new(),
        }
    }
}

pub(super) fn put(snap: &mut Snapshot, section: &str, who: &str, action: &str, value: String) {
    let key = format!("{section} | {who} | {action}");
    assert!(
        snap.insert(key.clone(), value).is_none(),
        "cell asked twice: {key}"
    );
}

/// One request; the status and the body as text.
pub(super) async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut req = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        req = req.header(*name, value.as_str());
    }
    let body = match body {
        Some(v) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = router
        .clone()
        .oneshot(req.body(body).expect("request"))
        .await
        .expect("oneshot");
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A status as a cell: the number alone, so a reworded error body moves
/// nothing.
pub(super) fn status(code: StatusCode) -> String {
    code.as_u16().to_string()
}

#[tokio::test]
async fn authz_parity_snapshot() {
    let db = common::test_db_with(Schema::Central).await;
    oxy_authn::built_in::set_auth_configured(true);
    oxy_authn::token::cache::clear();
    seed::seed(&db).await;

    let mut snap = Snapshot::new();
    let world = World {
        cookies: sessions(&db, &mut snap).await,
        db,
        flat: flat_api(),
    };
    open_assume_sessions(&world, &mut snap).await;
    for p in PERSONAS.iter().filter(|p| p.deleted) {
        seed::delete_user(&world.db, p.user_id()).await;
    }

    // Reads first, then the idempotent writes, then the writes that change a
    // per-persona target: no cell is asked after a write it could see.
    store_ops::cells(&world, &mut snap).await;
    documents::cells(&world, &mut snap).await;
    ladder::cells(&world, &mut snap).await;
    settings::cells(&world, &mut snap).await;
    crew::cells(&world, &mut snap).await;
    crew::kiosk_cells(&world, &mut snap).await;

    pinned_cells(&snap);
    no_degenerate_action(&snap);
    compare_with_golden(&snap);
}

/// A browser session for every persona, minted as sign-in mints one.
async fn sessions(db: &DatabaseConnection, snap: &mut Snapshot) -> BTreeMap<&'static str, String> {
    let mut cookies = BTreeMap::new();
    for p in PERSONAS {
        let user = entity::users::Entity::find_by_id(p.user_id())
            .one(db)
            .await
            .expect("read persona")
            .expect("persona seeded");
        let minted = oxy_surface_core::session::create_auth_token(
            &oxy_authn::session_authn::SessionKeyAuthn::new(oxy_authn::ports::AuthPlatform::new(
                oxy_platform::ProcessPlatformDb,
            )),
            &oxy_platform::ProcessPlatformDb,
            user,
        )
        .await;
        let outcome = match minted {
            Ok(jwt) => {
                cookies.insert(p.key, format!("oxy_session={jwt}"));
                "minted".to_string()
            }
            Err(e) => format!("refused {e:?}"),
        };
        put(snap, "session", p.key, "mint", outcome);
    }
    cookies
}

/// `POST /assume` for the personas that hold one; the answer is a cell too.
async fn open_assume_sessions(world: &World, snap: &mut Snapshot) {
    for p in PERSONAS.iter().filter(|p| p.assume || p.staff.is_some()) {
        let action = if p.assume { "open" } else { "not_opened" };
        if !p.assume {
            put(snap, "assume", p.key, action, "-".into());
            continue;
        }
        let (code, _) = send(
            &world.flat,
            "POST",
            "/assume",
            &world.headers(p.key),
            Some(json!({ "org_id": seed::ORG, "reason": "parity snapshot" })),
        )
        .await;
        put(snap, "assume", p.key, action, status(code));
    }
}

/// The cells this snapshot exists for, asserted outright so the golden can
/// never quietly bless them away. The first is the #5033 hunk: a workspace
/// row elevates an org member, and never lowers an org officer.
fn pinned_cells(snap: &Snapshot) {
    let at = |who: &str, action: &str| {
        let cell = snap
            .get(&format!("ladder | {who} | {action}"))
            .unwrap_or_else(|| panic!("no cell ladder | {who} | {action}"));
        // `/role` answers `<workspace role> org=<org role>`; the pins are
        // about the workspace role.
        cell.split(" org=").next().unwrap_or_default().to_string()
    };
    assert_eq!(at("org_member", "session /role"), "200 member");
    assert_eq!(at("member+ws_admin", "session /role"), "200 admin");
    assert_eq!(at("member+ws_owner", "session /role"), "200 owner");
    assert_eq!(at("member+ws_viewer", "session /role"), "200 member");
    assert_eq!(at("admin+ws_viewer", "session /role"), "200 admin");
    assert_eq!(at("owner+ws_viewer", "session /role"), "200 owner");
    // A real membership outranks an assume session, at every door: the
    // workspace role, the org-admin guard, and the documents' officer read.
    assert_eq!(at("staff_member_assumed", "session /role"), "200 member");
    assert_eq!(at("staff_assumed", "session /role"), "200 owner");
    for (cell, want) in [
        ("crew | staff_member_assumed | GET workers", "403"),
        ("crew | staff_assumed | GET workers", "200"),
        (
            "documents | staff_member_assumed | read standing",
            "member officer=false",
        ),
        (
            "documents | staff_assumed | read standing",
            "member officer=true",
        ),
    ] {
        assert_eq!(snap.get(cell).map(String::as_str), Some(want), "{cell}");
    }
    // A ceiling caps whatever the role came from, the override included.
    assert_eq!(at("org_owner", "token@viewer /role"), "200 viewer");
    assert_eq!(at("org_owner", "token@owner /role"), "200 owner");
    assert_eq!(at("member+ws_admin", "token@member /role"), "200 member");
    assert_eq!(at("member+ws_admin", "token@owner /role"), "200 admin");
    assert_ne!(
        at("org_member", "session POST /manage"),
        at("member+ws_admin", "session POST /manage"),
        "the override must be visible: an elevated member manages, a plain one does not"
    );
}

/// A fixture mistake that refuses everyone (a session that never
/// authenticates, a route that 404s) diffs to zero on every tree. So every
/// action must answer at least two different ways across the personas,
/// except the few that are uniform by design.
fn no_degenerate_action(snap: &Snapshot) {
    const UNIFORM: &[&str] = &["session | mint", "assume | not_opened", "assume | open"];
    let mut answers: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (key, value) in snap {
        let mut parts = key.split(" | ");
        let (section, _who, action) = (parts.next(), parts.next(), parts.next());
        if let (Some(section), Some(action)) = (section, action) {
            answers
                .entry(format!("{section} | {action}"))
                .or_default()
                .insert(value);
        }
    }
    let degenerate: Vec<_> = answers
        .iter()
        .filter(|(action, values)| {
            values.len() < 2
                && !UNIFORM.contains(&action.as_str())
                && !action.starts_with("kiosk |")
                // A token's answers are uniform per ceiling by design; the
                // ceilings are pinned in `pinned_cells` instead.
                && !action.contains("token@")
        })
        .map(|(action, values)| format!("{action} -> {values:?}"))
        .collect();
    assert!(
        degenerate.is_empty(),
        "actions answered one way for everyone (a fixture bug, not a decision):\n{}",
        degenerate.join("\n")
    );
}

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/integration/token_auth/authz_parity/golden.json"
);

fn compare_with_golden(snap: &Snapshot) {
    let actual = format!(
        "{}\n",
        serde_json::to_string_pretty(snap).expect("snapshot serializes")
    );
    if std::env::var_os("AUTHZ_PARITY_BLESS").is_some() {
        std::fs::write(GOLDEN, &actual).expect("write golden");
        return;
    }
    // Read at compile time: the test may run from a nextest archive, away
    // from the checkout `GOLDEN` names. The path is only for blessing.
    let golden: Snapshot =
        serde_json::from_str(include_str!("golden.json")).expect("the golden parses");
    let keys: BTreeSet<&String> = golden.keys().chain(snap.keys()).collect();
    let diffs: Vec<String> = keys
        .into_iter()
        .filter(|k| golden.get(*k) != snap.get(*k))
        .map(|k| {
            let show = |v: Option<&String>| v.map_or("<absent>", String::as_str).to_string();
            format!("{k}: {} -> {}", show(golden.get(k)), show(snap.get(k)))
        })
        .collect();
    println!("authz parity: {} cells", snap.len());
    if !diffs.is_empty() {
        println!("AUTHZ_PARITY_ACTUAL_BEGIN\n{actual}AUTHZ_PARITY_ACTUAL_END");
        panic!(
            "{} authz parity cells differ from the golden (golden -> actual):\n{}",
            diffs.len(),
            diffs.join("\n")
        );
    }
}
