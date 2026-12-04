//! The enforcement driver port: what a domain asks of authorization.
//!
//! `oxy-server-authz` implements it (`oxy_server_authz::enforcer`), and the
//! host holds the one implementation on `AppState` as an `Arc<dyn
//! AuthzEnforcer>`; every [`Caller`] carries one too ([`Caller::authz`]), so code
//! that holds a caller but no `AppState` reaches it. A domain that enforces
//! through this trait needs neither `oxy-server-authz` nor `oxy-auth`.
//!
//! **The port adds no decision.** Each method is one existing
//! `oxy-server-authz` function, under its own name, so a call site reads the
//! same through the port as it did directly:
//!
//! | Method | Delegates to |
//! | --- | --- |
//! | [`AuthzEnforcer::enforce_for`] | `oxy_server_authz::enforce_for` |
//! | [`AuthzEnforcer::load_principal_facts`] | `loader::load_principal_facts` |
//! | [`AuthzEnforcer::load_principal_facts_scoped`] | `loader::load_principal_facts_scoped` |
//! | [`AuthzEnforcer::platform_reaches`] | `globals::platform_reaches` |
//! | [`AuthzEnforcer::platform_reaches_checked`] | `globals::platform_reaches_checked` |
//! | [`AuthzEnforcer::platform_standing`] | `globals::platform_standing` |
//! | [`AuthzEnforcer::platform_standing_checked`] | `globals::platform_standing_checked` |
//! | [`AuthzEnforcer::invalidate_admin_cache`] | `globals::invalidate_admin_cache` |
//! | [`AuthzEnforcer::partner_grants_app_access`] | `partner_authz::partner_grants_app_access` |
//! | [`AuthzEnforcer::partner_reach`] | `partner_authz::partner_reach` |
//! | [`AuthzEnforcer::may_act_as`] | `assume_authority::may_act_as` |
//! | [`AuthzEnforcer::is_session_live`] | `assume_liveness::is_session_live` |
//! | [`AuthzEnforcer::live_assumed_org_ids`] | `assume_liveness::live_assumed_org_ids` |
//! | [`AuthzEnforcer::request_facts`] | `request_facts` (over the request's extensions) |
//! | [`AuthzEnforcer::may_preview`] | `role_guards::may_preview` (over the request's extensions) |
//!
//! So the rule holds through the port: a decision is `existing_allow &&
//! allows(..)`. [`AuthzEnforcer::enforce_for`] is that conjunction; the facts
//! reads hand back facts for the caller's own `oxy_authz::enforce` or
//! `oxy_authz::allows`; the platform and partner reads are the shipped checks
//! a caller passes as `existing_allow`. No method answers "allowed" from
//! anything but those.
//!
//! **No method takes a database** (domain T0-c1, decision F). The
//! implementation opens the platform database itself, through the platform
//! port it holds, and only when it has to: [`AuthzEnforcer::request_facts`]
//! answers a memoized read without connecting at all. **A failed open
//! answers as an unknown read**: each method gives what its function gives
//! when its query fails (or stricter, where that function would have answered
//! from a warm cache), and every one of those answers is closed: a `bool` is
//! `false` or no more than the `existing_allow` it was given, a list is empty,
//! a facts read is `None`, a `_checked` read is `Err`, and the display flags
//! keep only what needs no query (an `OXY_OWNER`'s standing). Until T0-c1 the
//! caller opened the connection and decided what a failed open cost.
//!
//! **Unknown is not "no".** The facts reads answer `None` when the facts could
//! not be read, and the `_checked` reads answer `Err`, exactly as the functions
//! they delegate to; each caller still decides what unknown costs it.

use async_trait::async_trait;
use http::Extensions;
use oxy_authz::{Action, Cap, PrincipalFacts, Resource};
use uuid::Uuid;

use crate::assume::ActingAs;
use crate::caller::Caller;
use crate::error::AuthzError;
use crate::partner::PartnerReach;
use crate::platform::{Checked, PlatformFlags};

/// One ring to enforce: the arguments `oxy_server_authz::enforce_for` takes
/// after the database and the caller, grouped.
#[derive(Clone, Debug)]
pub struct Enforce<'a> {
    /// The call site's name in the `authz` tracing output.
    pub label: &'a str,
    pub action: Action,
    pub resource: Resource,
    /// The shipped check. The decision is `existing_allow && allows(..)`, so the
    /// model can only subtract from it.
    pub existing_allow: bool,
}

/// The authorization enforcement driver port. See the module doc for what each
/// method delegates to.
#[async_trait]
pub trait AuthzEnforcer: Send + Sync {
    /// `existing_allow && allows(..)` over the caller's facts, capped by the
    /// token the request arrived with. Unknown facts defer to `existing_allow`
    /// for a session and deny for a narrowing token.
    async fn enforce_for(&self, caller: &Caller, ask: Enforce<'_>) -> bool;

    /// The caller's facts, or `None` when they could not be read.
    async fn load_principal_facts(&self, caller: &Caller) -> Option<PrincipalFacts>;

    /// As [`Self::load_principal_facts`]; `include_workspace_facts = false`
    /// skips the `workspace_members` read only the WorkspaceAdmin ring needs.
    async fn load_principal_facts_scoped(
        &self,
        caller: &Caller,
        include_workspace_facts: bool,
    ) -> Option<PrincipalFacts>;

    /// Does the caller's platform grant, as the credential carries it, give
    /// `cap` over `org_id`? An unreadable grant answers `false`.
    async fn platform_reaches(&self, caller: &Caller, cap: Cap, org_id: Uuid) -> bool;

    /// [`Self::platform_reaches`], telling "does not reach" from "could not
    /// find out" (`Err`).
    async fn platform_reaches_checked(
        &self,
        caller: &Caller,
        cap: Cap,
        org_id: Uuid,
    ) -> Result<bool, AuthzError>;

    /// The caller's platform standing **as flags to display**. Decides nothing.
    async fn platform_standing(&self, caller: &Caller) -> PlatformFlags;

    /// The flags and the grant behind them, or `None` when the grant lookup
    /// failed.
    async fn platform_standing_checked(&self, caller: &Caller) -> Option<Checked>;

    /// Drop the cached platform grants, after a write to them.
    fn invalidate_admin_cache(&self);

    /// Does a partner that manages `org_id` give the caller its data plane
    /// (`develop_apps` over that client)? Fails closed.
    async fn partner_grants_app_access(&self, caller: &Caller, org_id: Uuid) -> bool;

    /// The reach of the partner that manages `org_id`, for `cap`: does its
    /// managed set (as the credential covers it) hold the org, and does its
    /// ceiling hold the capability? `None` when no partner manages the org or
    /// the caller resolves no scope in it.
    ///
    /// The ceiling capability only, as publish authorization reads it: **not**
    /// the partner ring, which also applies the token's rules (see
    /// [`PartnerReach`]). Fails closed.
    async fn partner_reach(&self, caller: &Caller, org_id: Uuid, cap: Cap) -> Option<PartnerReach>;

    /// **Who may act as an org**: staff whose grant reaches it with
    /// `ManageOrgSettings`, or a partner assigned the client with
    /// `develop_apps`. Independent of any session; ask
    /// [`Self::is_session_live`] for that, and only when this is `Some`.
    async fn may_act_as(&self, caller: &Caller, org_id: Uuid) -> Option<ActingAs>;

    /// Whether the caller's credential holds a live assume-role session for
    /// `org_id`. Fails closed.
    async fn is_session_live(&self, caller: &Caller, org_id: Uuid) -> bool;

    /// Every org the caller's credential holds a live assume-role session for.
    /// Fails closed (empty).
    async fn live_assumed_org_ids(&self, caller: &Caller) -> Vec<Uuid>;

    /// The facts of the request these extensions belong to, loaded once and
    /// memoized there, capped by the credential the request arrived with.
    /// `None` means **unknown** (no authenticated user, a database that could
    /// not be opened, a failed lookup), never "no standing"; only a successful
    /// load is memoized, and a memoized answer opens no connection.
    async fn request_facts(&self, extensions: &mut Extensions) -> Option<PrincipalFacts>;

    /// May the caller of this request preview the workspace in its extensions
    /// (`Action::WorkspacePreview`, over the shipped staff door)? `false` with
    /// no workspace, no org or no caller: previews fail closed, and so does a
    /// database that could not be opened.
    async fn may_preview(&self, extensions: &mut Extensions) -> bool;
}
