//! This crate's implementation of the enforcement driver port,
//! [`contracts_authz::AuthzEnforcer`].
//!
//! Every method is one call to the function of the same name here, with the
//! port's [`contracts_authz::Caller`] wrapped back into [`Caller`]. The wrap is a
//! clone of the same values, the grant memo's `Arc` included, so a read through
//! the port and a guard of the same request share one uncached grant read, and
//! answer exactly what the direct call answers. Nothing is decided here.
//!
//! The host builds it once ([`enforcer`]) and keeps it on `AppState`
//! (`oxy_server::app_state::AppState::authz`, `oxy-server`'s since domain S1-6c).

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::Extensions;
use contracts_authz::{
    ActingAs, AuthzEnforcer, AuthzError, Checked, Enforce, PartnerReach, PlatformFlags,
};
use entity::platform_db::InstalledPlatformDb;
use oxy_authz::{Cap, PrincipalFacts, TokenReach};
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::caller::Caller;
use crate::platform_db::PlatformDatabase;

/// The enforcement port, answered by this crate's functions over the platform
/// database it opens itself (domain T0-c1, decision F).
///
/// **A failed open answers as an unknown read.** Each method then gives the
/// answer its function gives when its query fails, worked out here without a
/// connection: `false`, `None`, empty or `Err`, and what needs no query (a
/// Global Owner's `OXY_OWNER` standing; a session's shipped check, which the
/// model may only subtract from). Never more: where the function would have
/// answered from a warm cache, a failed open answers as if the cache were cold,
/// which is stricter. Until T0-c1 every caller opened the connection and passed
/// it in.
#[derive(Clone)]
pub struct ServerAuthz {
    platform: PlatformDatabase,
}

impl ServerAuthz {
    /// The enforcer over `platform`: what a test hands a database that is down.
    pub fn over(platform: PlatformDatabase) -> Self {
        Self { platform }
    }

    /// The platform database, or `None` (logged) when it cannot be opened.
    async fn open(&self, read: &'static str) -> Option<DatabaseConnection> {
        match self.platform.connect().await {
            Ok(db) => Some(db),
            Err(error) => {
                tracing::warn!(
                    target: "authz",
                    read,
                    %error,
                    "the platform database could not be opened; the read answers as unknown"
                );
                None
            }
        }
    }
}

impl Default for ServerAuthz {
    /// Over the platform port the process installed at boot
    /// (`oxy_platform::ProcessPlatformDb::install`, which `oxy-server` runs for
    /// every command), looked up at each open: the one production database,
    /// which the guards also read.
    fn default() -> Self {
        Self::over(InstalledPlatformDb::<OxyError>::shared())
    }
}

/// The one implementation of the port, for the host to hold on `AppState`, and
/// the one every caller this crate builds carries ([`Caller::of`],
/// [`Caller::without_credential`]). Its caches are process statics and its
/// database is the installed platform port, so every handle is the same
/// enforcer.
pub fn enforcer() -> Arc<dyn AuthzEnforcer> {
    Arc::new(ServerAuthz::default())
}

/// The wrapper the existing functions take, holding the port caller's values.
fn wrap(caller: &contracts_authz::Caller) -> Caller {
    Caller::from(caller.clone())
}

fn unavailable(error: impl std::fmt::Display) -> AuthzError {
    AuthzError::Unavailable(error.to_string())
}

/// What `crate::enforce_for` answers when the facts cannot be read: the shipped
/// check for a session, a refusal for a token that narrows its bearer.
fn enforce_unknown(caller: &contracts_authz::Caller, existing_allow: bool) -> bool {
    existing_allow && !caller.reach().is_some_and(TokenReach::narrows)
}

#[async_trait]
impl AuthzEnforcer for ServerAuthz {
    async fn enforce_for(&self, caller: &contracts_authz::Caller, ask: Enforce<'_>) -> bool {
        let Some(db) = self.open("enforce_for").await else {
            return enforce_unknown(caller, ask.existing_allow);
        };
        crate::enforce_for(
            &db,
            &wrap(caller),
            ask.label,
            ask.action,
            ask.resource,
            ask.existing_allow,
        )
        .await
    }

    async fn load_principal_facts(
        &self,
        caller: &contracts_authz::Caller,
    ) -> Option<PrincipalFacts> {
        let db = self.open("load_principal_facts").await?;
        crate::loader::load_principal_facts(&db, &wrap(caller)).await
    }

    async fn load_principal_facts_scoped(
        &self,
        caller: &contracts_authz::Caller,
        include_workspace_facts: bool,
    ) -> Option<PrincipalFacts> {
        let db = self.open("load_principal_facts_scoped").await?;
        crate::loader::load_principal_facts_scoped(&db, &wrap(caller), include_workspace_facts)
            .await
    }

    async fn platform_reaches(
        &self,
        caller: &contracts_authz::Caller,
        cap: Cap,
        org_id: Uuid,
    ) -> bool {
        let Some(db) = self.open("platform_reaches").await else {
            return crate::globals::is_global_owner(&wrap(caller));
        };
        crate::globals::platform_reaches(&db, &wrap(caller), cap, org_id).await
    }

    async fn platform_reaches_checked(
        &self,
        caller: &contracts_authz::Caller,
        cap: Cap,
        org_id: Uuid,
    ) -> Result<bool, AuthzError> {
        let caller = wrap(caller);
        let db = match self.platform.connect().await {
            Ok(db) => db,
            Err(_) if crate::globals::is_global_owner(&caller) => return Ok(true),
            Err(error) => return Err(unavailable(error)),
        };
        crate::globals::platform_reaches_checked(&db, &caller, cap, org_id)
            .await
            .map_err(unavailable)
    }

    async fn platform_standing(&self, caller: &contracts_authz::Caller) -> PlatformFlags {
        let Some(db) = self.open("platform_standing").await else {
            return crate::globals::platform_standing_offline(&wrap(caller));
        };
        crate::globals::platform_standing(&db, &wrap(caller)).await
    }

    async fn platform_standing_checked(&self, caller: &contracts_authz::Caller) -> Option<Checked> {
        let db = self.open("platform_standing_checked").await?;
        crate::globals::platform_standing_checked(&db, &wrap(caller)).await
    }

    fn invalidate_admin_cache(&self) {
        crate::globals::invalidate_admin_cache();
    }

    async fn partner_grants_app_access(
        &self,
        caller: &contracts_authz::Caller,
        org_id: Uuid,
    ) -> bool {
        let Some(db) = self.open("partner_grants_app_access").await else {
            return false;
        };
        crate::partner_authz::partner_grants_app_access(&db, &wrap(caller), org_id).await
    }

    async fn partner_reach(
        &self,
        caller: &contracts_authz::Caller,
        org_id: Uuid,
        cap: Cap,
    ) -> Option<PartnerReach> {
        let db = self.open("partner_reach").await?;
        crate::partner_authz::partner_reach(&db, &wrap(caller), org_id, cap).await
    }

    async fn may_act_as(&self, caller: &contracts_authz::Caller, org_id: Uuid) -> Option<ActingAs> {
        let Some(db) = self.open("may_act_as").await else {
            // `platform_reaches` answers a Global Owner with no query; the
            // partner half needs the database.
            return crate::globals::is_global_owner(&wrap(caller)).then_some(ActingAs::Staff);
        };
        crate::assume_authority::may_act_as(&db, &wrap(caller), org_id).await
    }

    async fn is_session_live(&self, caller: &contracts_authz::Caller, org_id: Uuid) -> bool {
        let Some(db) = self.open("is_session_live").await else {
            return false;
        };
        crate::assume_liveness::is_session_live(&db, &wrap(caller), org_id).await
    }

    async fn live_assumed_org_ids(&self, caller: &contracts_authz::Caller) -> Vec<Uuid> {
        let Some(db) = self.open("live_assumed_org_ids").await else {
            return Vec::new();
        };
        crate::assume_liveness::live_assumed_org_ids(&db, &wrap(caller)).await
    }

    async fn request_facts(&self, extensions: &mut Extensions) -> Option<PrincipalFacts> {
        // A memoized answer opens no connection, as `request_facts_with` reads it.
        if let Some(facts) = extensions.get::<PrincipalFacts>() {
            return Some(facts.clone());
        }
        let db = self.open("request_facts").await?;
        crate::request_facts_with(&db, extensions).await
    }

    async fn may_preview(&self, extensions: &mut Extensions) -> bool {
        // Previews fail closed for everyone when the database cannot be opened,
        // as `preview_guard::may_preview_in` answers and the preview pin did
        // before T0-c1.
        let Some(db) = self.open("may_preview").await else {
            return false;
        };
        crate::preview_guard::may_preview_on(&db, extensions).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
            .block_on(future)
    }

    /// Every caller the wrapper builds carries this crate's enforcer: asked
    /// through `caller.authz()`, it answers as `request_facts_with` does (from the
    /// memo, so no database). This is what a domain holding a caller relies on,
    /// with no `AppState` and no process global.
    #[test]
    fn a_wrapper_built_caller_carries_server_authz() {
        let user = oxy_auth::types::AuthenticatedUser {
            id: Uuid::from_u128(1),
            email: Some("ada@example.com".into()),
            name: "Ada".into(),
            picture: None,
            status: entity::users::UserStatus::Active,
            credential: None,
        };
        let mut request = Extensions::new();
        oxy_auth::attach_user(&mut request, user.clone(), None);
        let callers = [
            Caller::of(&user, None),
            Caller::from_user(&user),
            Caller::from_extensions(&request).expect("a user in the extensions"),
            Caller::of_request(&request, &user),
            Caller::without_credential(user.id, "ada@example.com"),
        ];
        for caller in callers {
            let mut extensions = Extensions::new();
            extensions.insert(PrincipalFacts {
                member_orgs: vec![Uuid::from_u128(7)],
                ..Default::default()
            });
            let read = block_on(caller.authz().request_facts(&mut extensions));
            assert_eq!(read.map(|f| f.member_orgs), Some(vec![Uuid::from_u128(7)]));
            // The port's caller it converts to keeps the same enforcer.
            let port: contracts_authz::Caller = caller.into();
            assert!(!block_on(port.authz().may_preview(&mut Extensions::new())));
        }
    }

    /// The handle is not part of who a caller is: the same parts compare equal.
    #[test]
    fn callers_equal_by_their_parts_compare_equal_whatever_their_handle() {
        let a = Caller::without_credential(Uuid::from_u128(1), "ada@example.com");
        let b = Caller::from(contracts_authz::Caller::without_credential(
            Uuid::from_u128(1),
            "ada@example.com",
            Arc::new(ServerAuthz::default()),
        ));
        assert_eq!(a, b);
    }

    /// The enforcer over a platform database that is down: every open fails.
    fn down() -> ServerAuthz {
        ServerAuthz::over(Arc::new(crate::platform_db::test_support::NoDatabase))
    }

    /// **A failed open answers as an unknown read** (domain T0-c1, decision F):
    /// with the platform database down, every read answers what its function
    /// answers when a query fails, and none answers "allowed" on its own. This is the
    /// PR's table, row by row, for a session caller who is not an `OXY_OWNER`.
    #[test]
    fn every_read_answers_as_a_failed_read_when_the_database_cannot_be_opened() {
        let authz = down();
        let caller: contracts_authz::Caller =
            Caller::without_credential(Uuid::from_u128(1), "ada@example.com").into();
        let org = Uuid::from_u128(7);
        let ask = |existing_allow| Enforce {
            label: "test.failed_open",
            action: oxy_authz::Action::AppNonProduction,
            resource: oxy_authz::Resource::app(Uuid::from_u128(9), org),
            existing_allow,
        };
        block_on(async {
            // Unknown facts: a session defers to the shipped check (the model
            // only subtracts), so the answer is never more than `existing_allow`.
            assert!(authz.enforce_for(&caller, ask(true)).await, "defers");
            assert!(!authz.enforce_for(&caller, ask(false)).await, "never adds");
            assert!(authz.load_principal_facts(&caller).await.is_none());
            assert!(
                authz
                    .load_principal_facts_scoped(&caller, true)
                    .await
                    .is_none()
            );
            assert!(!authz.platform_reaches(&caller, Cap::DevelopApps, org).await);
            assert!(matches!(
                authz
                    .platform_reaches_checked(&caller, Cap::DevelopApps, org)
                    .await,
                Err(AuthzError::Unavailable(_))
            ));
            assert_eq!(
                authz.platform_standing(&caller).await,
                PlatformFlags::default()
            );
            assert!(authz.platform_standing_checked(&caller).await.is_none());
            assert!(!authz.partner_grants_app_access(&caller, org).await);
            assert!(
                authz
                    .partner_reach(&caller, org, Cap::ManageApps)
                    .await
                    .is_none()
            );
            assert!(authz.may_act_as(&caller, org).await.is_none());
            assert!(!authz.is_session_live(&caller, org).await);
            assert!(authz.live_assumed_org_ids(&caller).await.is_empty());
            assert!(authz.request_facts(&mut Extensions::new()).await.is_none());
            assert!(!authz.may_preview(&mut Extensions::new()).await);
        });
    }

    /// The port's facts read answers from the memo in the request's extensions,
    /// exactly as `request_facts(parts)` does: no caller, no database needed.
    #[test]
    fn the_ports_request_facts_reads_the_memo() {
        let facts = PrincipalFacts {
            member_orgs: vec![Uuid::from_u128(7)],
            ..Default::default()
        };
        let mut extensions = Extensions::new();
        extensions.insert(facts);
        let read = block_on(down().request_facts(&mut extensions));
        assert_eq!(read.map(|f| f.member_orgs), Some(vec![Uuid::from_u128(7)]));
    }

    /// With no workspace in the extensions there is nothing to preview: the port
    /// answers `false` before it reads anything, as the guard does.
    #[test]
    fn the_ports_may_preview_fails_closed_without_a_workspace() {
        let mut extensions = Extensions::new();
        let may = block_on(down().may_preview(&mut extensions));
        assert!(!may);
    }

    /// The port's caller and this crate's are the same values: wrapping one
    /// back keeps every read, and the memo a guard filled is the one a port
    /// read sees.
    #[test]
    fn a_wrapped_port_caller_is_the_caller_it_came_from() {
        let caller = Caller::without_credential(Uuid::from_u128(1), "ada@example.com");
        let grant = oxy_authz::PlatformStanding::from_role(
            oxy_authz::PlatformRole::AppOperator,
            oxy_authz::Scope::All,
        );
        caller.grant_memo().set(Some(grant.clone()));

        let port: contracts_authz::Caller = caller.clone().into();
        let back = wrap(&port);

        assert_eq!(back, caller);
        assert_eq!(back.email(), "ada@example.com");
        assert_eq!(back.grant_memo().get(), Some(Some(grant)));
    }

    /// A credential's expiry survives the plain projection to the nanosecond.
    #[test]
    fn a_token_expiry_round_trips_through_the_projection() {
        use chrono::TimeZone;
        let at = chrono::Utc
            .timestamp_opt(1_900_000_000, 123_456_789)
            .single()
            .expect("a valid instant");
        let user = oxy_auth::types::AuthenticatedUser {
            id: Uuid::from_u128(1),
            email: Some("ada@example.com".into()),
            name: "Ada".into(),
            picture: None,
            status: entity::users::UserStatus::Active,
            credential: None,
        };
        let credential = oxy_auth::token::CredentialContext {
            token_id: Uuid::from_u128(9),
            kind: oxy_auth::token::StoredKind::Personal,
            principal_user_id: Uuid::from_u128(1),
            all_access: true,
            platform: true,
            partner: true,
            name: "t".into(),
            display_prefix: "oxy_pat_Ab3x".into(),
            blocked_orgs: Vec::new(),
            expires_at: Some(at),
            service_account: None,
            grants: Vec::new(),
            app_publish: Vec::new(),
            app_sandbox: Vec::new(),
            app_access: None,
        };
        let caller = Caller::of(&user, Some(&credential));
        assert_eq!(caller.token_expires_at(), Some(at));
        assert_eq!(wrap(caller.as_contract()).token_expires_at(), Some(at));
    }
}
