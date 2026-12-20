//! Who is asking, as a function run sees them: `ctx.env` and the identity
//! facts `ctx.user` carries beside the request's own (`app_role`,
//! `org_role`, `teams`, `reach`, `positions`). Resolved once per run, and for a query-mode
//! call before its lookup, so the run that follows a miss reuses them rather
//! than reading them again (H4).
//!
//! Everything is resolved server-side, so none of it can be forged by the
//! caller. `app_role` is what a function gates a privileged surface on (e.g.
//! the warehouse app's `?view=admin`) instead of a hard-coded email
//! allowlist; `org_role` and `teams` are tenant-internal standing, for a
//! function that wants to *explain* rather than gate.
//!
//! Only a human run resolves the org facts: a schedule executes under the
//! owner's id, and reporting `orgRole: "owner"` there would make an
//! owner-only branch fire on every tick.
//!
//! Concurrent, because these are independent reads and this is **pre-isolate
//! latency a caller waits on**. `env` is in here for the same reason: a miss
//! in `env_cache` lists the project's secrets and then fetches each match one
//! at a time. `join!` rather than `try_join!`: each fact keeps its own
//! fail-CLOSED posture, so a blip on one can't blank the other, and an
//! errored lookup yields no role, never "admin".
//!
//! **The digest** ([`ViewerFacts::digest`], rule 2) is what a cached result is
//! keyed by beside the function and the body: every fact here and everything
//! else a run is given of the request ([`Who`]). Two callers share a result
//! only when the function could not tell them apart.

use std::time::Instant;

use oxy_custom_apps::auth::OrgTeamRef;
use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;
use oxy_surface_core::operating_graph::reach::{Caller, Position, Reach, positions_held, reach_of};
use sea_orm::DatabaseConnection;
use sha2::{Digest, Sha256};
use tracing::error;
use uuid::Uuid;

use super::super::env_cache::{self, ResolvedEnv};
use oxy_custom_apps_runtime::env_policy::EnvPolicy;

/// What a digest starts with: a new encoding gets a new version.
const DIGEST_DOMAIN: &[u8] = b"oxy-fn-read-plane-viewer:v3\0";

/// What the facts are resolved for.
pub struct Asking<'a> {
    pub db: &'a DatabaseConnection,
    pub app: &'a entity::apps::Model,
    /// Who invoked, with the credential the request arrived with: an API
    /// token's grants and ceiling hold inside a function too.
    pub caller: &'a oxy_authz::Caller,
    /// The environment the run was admitted to, and what `ctx.env` reads.
    pub policy: &'a EnvPolicy,
    pub user_id: Uuid,
    pub org_id: Uuid,
    /// A person, the platform (a schedule, an Airway step or another system
    /// run), or a frontline device. Matched three ways below, never read as
    /// "a person or not": a device is neither, and must get neither a
    /// person's standing nor the system's everywhere.
    pub kind: CtxIdentityKind,
    /// The device's location, for a [`CtxIdentityKind::Device`] run: its
    /// whole reach. `None` for everyone else, and for a device placed nowhere.
    pub device_location: Option<Uuid>,
    /// The request asked to be tried as a member (`x-oxy-fn-as-role`, honoured
    /// on a dev sandbox only): `app_role` is lowered, and `reach` follows it.
    pub as_member: bool,
}

/// `ctx.env` and the identity facts of one run. Not `Debug`: `env` holds
/// secret values, and nothing may print them.
#[derive(Clone)]
pub struct ViewerFacts {
    pub(in crate::custom_apps_functions) env: ResolvedEnv,
    pub app_role: Option<String>,
    pub org_role: Option<String>,
    pub teams: Vec<OrgTeamRef>,
    pub reach: Reach,
    /// The positions the caller holds (`ctx.user.positions`), from the read
    /// that decided `reach`. Empty for the system, a device, and a lookup that
    /// failed — it never claims a position it did not read.
    pub positions: Vec<Position>,
    /// Whose facts these are ([`Asking::kind`]).
    pub kind: CtxIdentityKind,
}

/// Everything a query-mode run is given of the request beside its function,
/// its body and the facts: the caller, the credential they came with, and
/// what the request itself sent. The run is handed nothing else of it.
#[derive(Clone, Copy, Debug)]
pub struct Who<'a> {
    pub user_id: Uuid,
    pub email: Option<&'a str>,
    pub name: Option<&'a str>,
    pub picture: Option<&'a str>,
    /// The stored token the request arrived with
    /// (`oxy_authz::Caller::stored_token_id`); `None` for a login session.
    /// A token's grants and ceiling hold inside the run, so its results are
    /// its own.
    pub token: Option<Uuid>,
    pub sent: Sent<'a>,
}

/// What a query-mode run reads from the request itself (rule 6).
#[derive(Clone, Copy, Debug)]
pub struct Sent<'a> {
    /// `req.method`. The route admits `POST` alone (`route_preflight`); the
    /// key carries it anyway, so it does not rest on that check.
    pub method: &'a str,
    /// The one request header the run is given.
    pub content_type: Option<&'a str>,
}

/// The caller's app role, as `ctx.user.appRole` carries it and as a function's
/// `access` gate reads it: one resolution, so the two cannot disagree.
///
/// Asked for the environment the run was admitted to: a sandbox agent token
/// is the app's admin on a sandbox it created, and nowhere else. For every
/// other caller this is `resolve_app_role`, unchanged. A device holds no role
/// in the app and is not asked for one: its caller has no standing, and the
/// answer must not depend on that staying true.
///
/// `as_member` is `x-oxy-fn-as-role: member` on a sandbox ([`super::as_role`]):
/// it lowers an admin to a member and changes nothing else, so it can never
/// give a role the caller did not resolve to (`None` stays `None`).
pub(in crate::custom_apps_functions) async fn app_role_of(
    db: &DatabaseConnection,
    caller: &oxy_authz::Caller,
    app: &entity::apps::Model,
    environment: &oxy_surface_core::custom_app_environment::AppEnvironment,
    ask: RoleAsk,
) -> Result<Option<&'static str>, sea_orm::DbErr> {
    let role = match ask.kind {
        CtxIdentityKind::User | CtxIdentityKind::System => {
            oxy_custom_apps::agent::resolve_app_role_in(db, caller, app, environment).await?
        }
        CtxIdentityKind::Device => None,
    };
    Ok(lowered(role, ask.as_member))
}

/// Who is asking for a role, and whether the call asked to be a member.
#[derive(Clone, Copy)]
pub(in crate::custom_apps_functions) struct RoleAsk {
    pub kind: CtxIdentityKind,
    pub as_member: bool,
}

/// `role`, lowered to a member when asked: the one place a role is made
/// smaller. An admin becomes a member; a member and no role stay as they are.
pub(in crate::custom_apps_functions) fn lowered(
    role: Option<&'static str>,
    as_member: bool,
) -> Option<&'static str> {
    match (role, as_member) {
        (Some(role), true) if role == oxy_custom_apps::function_access::ADMIN => {
            Some(entity::app_members::ROLE_MEMBER)
        }
        (role, _) => role,
    }
}

/// Resolve every fact at once; a lookup that fails is logged and yields the
/// fact's closed value.
pub async fn resolve(asking: Asking<'_>) -> ViewerFacts {
    let a = &asking;
    let human = a.kind == CtxIdentityKind::User;
    let (env, app_role, org_standing, held) = tokio::join!(
        env_cache::resolve(a.db, a.app.project_id, a.app.id, a.policy),
        app_role_of(
            a.db,
            a.caller,
            a.app,
            a.policy.environment(),
            RoleAsk {
                kind: a.kind,
                as_member: a.as_member,
            },
        ),
        async {
            if human {
                // One membership read covers both the role and the teams gate.
                oxy_custom_apps::auth::resolve_org_standing(a.db, a.user_id, a.org_id).await
            } else {
                Ok((None, Vec::new()))
            }
        },
        async {
            // The caller's positions: what reach is decided from, and what
            // `ctx.user.positions` names. One read serves both. A schedule
            // has none to read: it reaches everywhere as the system.
            if human {
                positions_held(a.db, a.org_id, a.user_id).await
            } else {
                Ok(Vec::new())
            }
        },
    );
    let app_id = a.app.id;
    let app_role = app_role
        .unwrap_or_else(|e| {
            error!("app role lookup failed for app {app_id}: {e}");
            None
        })
        .map(str::to_string);
    let (org_role, teams) = org_standing.unwrap_or_else(|e| {
        error!("org standing lookup failed for app {app_id}: {e}");
        (None, Vec::new())
    });
    // Reach: the rule over the facts above. Fail-closed like its siblings: a
    // positions read that errored yields nowhere, never everywhere.
    let (reach, positions) = match a.kind {
        CtxIdentityKind::User | CtxIdentityKind::System => {
            let caller = Caller {
                system: a.kind == CtxIdentityKind::System,
                app_admin: app_role.as_deref() == Some("admin"),
                member: org_role.is_some(),
            };
            match held {
                Ok(positions) => {
                    let held: Vec<_> = positions.iter().map(Position::held).collect();
                    (reach_of(caller, &held), positions)
                }
                Err(e) => {
                    error!("reach lookup failed for app {app_id}: {e}");
                    (Reach::nowhere(), Vec::new())
                }
            }
        }
        // A device reaches where it stands, and nowhere when it stands
        // nowhere — never the system's everywhere.
        // It holds no position either: it stands somewhere, it is not rostered.
        CtxIdentityKind::Device => (
            Reach {
                everywhere: false,
                via: None,
                locations: a.device_location.into_iter().collect(),
            },
            Vec::new(),
        ),
    };
    ViewerFacts {
        env,
        app_role,
        org_role: org_role.map(str::to_string),
        teams,
        reach,
        positions,
        kind: a.kind,
    }
}

/// The facts of a route caller and the digest their result is keyed by:
/// what a query-mode call resolves before its lookup.
pub async fn of_route_caller(
    db: &DatabaseConnection,
    outcome: &oxy_custom_apps::authenticate::AuthOutcome,
    policy: &EnvPolicy,
    sent: Sent<'_>,
    as_member: bool,
) -> (ViewerFacts, [u8; 32]) {
    let started = Instant::now();
    let facts = resolve(Asking {
        db,
        app: &outcome.app,
        caller: &outcome.caller,
        policy,
        user_id: outcome.user_id,
        org_id: outcome.app.org_id,
        kind: if outcome.device.is_some() {
            CtxIdentityKind::Device
        } else {
            CtxIdentityKind::User
        },
        device_location: outcome.device.as_ref().and_then(|d| d.location_id),
        as_member,
    })
    .await;
    let digest = facts.digest(&Who {
        user_id: outcome.user_id,
        email: outcome.user_email.as_deref(),
        name: Some(&outcome.user_name),
        picture: outcome.user_picture.as_deref(),
        token: outcome.caller.stored_token_id(),
        sent,
    });
    oxy_telemetry::metrics::record::read_plane_viewer_facts(started.elapsed().as_secs_f64());
    (facts, digest)
}

impl ViewerFacts {
    /// SHA-256 over every fact and `who`: a role, team, reach, secret,
    /// display, credential, method or `content-type` change gives another
    /// digest. Every field is length-prefixed
    /// and every list counted, so no field's bytes can be read as another's.
    pub fn digest(&self, who: &Who<'_>) -> [u8; 32] {
        let mut d = Sha256::new();
        d.update(DIGEST_DOMAIN);
        field(&mut d, who.user_id.as_bytes());
        for text in [who.email, who.name, who.picture] {
            optional(&mut d, text);
        }
        // No token is the empty field; a token id is always 16 bytes.
        let token = who
            .token
            .as_ref()
            .map_or(&[][..], |t| t.as_bytes().as_slice());
        field(&mut d, token);
        field(&mut d, who.sent.method.as_bytes());
        optional(&mut d, who.sent.content_type);
        // A person 1 and the system 0, as the boolean this replaced wrote
        // them, so no digest already keyed moves; a device is 2.
        d.update([match self.kind {
            CtxIdentityKind::System => 0u8,
            CtxIdentityKind::User => 1,
            CtxIdentityKind::Device => 2,
        }]);
        optional(&mut d, self.app_role.as_deref());
        optional(&mut d, self.org_role.as_deref());
        let mut teams: Vec<&OrgTeamRef> = self.teams.iter().collect();
        teams.sort_by_key(|t| t.id);
        count(&mut d, teams.len());
        for team in teams {
            field(&mut d, team.id.as_bytes());
            field(&mut d, team.name.as_bytes());
        }
        d.update([u8::from(self.reach.everywhere)]);
        optional(&mut d, self.reach.via);
        count(&mut d, self.reach.locations.len());
        for location in &self.reach.locations {
            field(&mut d, location.as_bytes());
        }
        self.digest_positions(&mut d);
        // The workspace role: a read-only function declares no write
        // destination, so its run never resolves one (`should_resolve_role`).
        optional(&mut d, None);
        self.digest_env(&mut d);
        d.finalize().into()
    }

    /// The positions a function can read off `ctx.user`: one result is never
    /// shared by callers who hold different ones. Sorted, so the same set
    /// digests the same whatever order it was resolved in.
    fn digest_positions(&self, d: &mut Sha256) {
        let mut positions: Vec<&Position> = self.positions.iter().collect();
        positions.sort_by_key(|p| (p.id, p.location_id));
        count(d, positions.len());
        for p in positions {
            field(d, p.id.as_bytes());
            field(d, p.name.as_bytes());
            field(d, p.scope.as_bytes());
            optional(d, p.location_id.map(|l| l.to_string()).as_deref());
        }
    }

    fn digest_env(&self, d: &mut Sha256) {
        count(d, self.env.values.len());
        for (key, value) in &self.env.values {
            field(d, key.as_bytes());
            field(d, value.as_bytes());
        }
        for keys in [&self.env.read_through_fallback, &self.env.shared_secrets] {
            count(d, keys.len());
            for key in keys {
                field(d, key.as_bytes());
            }
        }
    }
}

impl<'a> Asking<'a> {
    /// What a run asks for when no lookup resolved its facts first.
    pub(in crate::custom_apps_functions) fn of_run(args: &'a super::super::RunArgs<'_>) -> Self {
        Self {
            db: args.db,
            app: args.app,
            caller: &args.caller,
            policy: &args.policy,
            user_id: args.user_id,
            org_id: args.org_id,
            kind: args.identity_kind,
            device_location: args.device_location,
            as_member: args.as_member,
        }
    }
}

fn count(d: &mut Sha256, n: usize) {
    d.update((n as u64).to_be_bytes());
}

fn field(d: &mut Sha256, bytes: &[u8]) {
    count(d, bytes.len());
    d.update(bytes);
}

fn optional(d: &mut Sha256, text: Option<&str>) {
    match text {
        None => d.update([0]),
        Some(text) => {
            d.update([1]);
            field(d, text.as_bytes());
        }
    }
}

#[cfg(test)]
#[path = "viewer_facts_tests.rs"]
mod tests;
