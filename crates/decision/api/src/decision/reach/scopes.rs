//! One caller's scopes over several runs: a page of the list, a comparison's sides, a
//! series' windows (DE-27). Each is resolved once per what it depends on, for the life of one
//! request; never kept across requests or callers.

use std::collections::BTreeMap;

use entity::decision_runs;
use oxy_authz::Principal;
use oxy_surface_core::operating_graph::reach::Reach;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::{
    EntityPlaces, EntityScope, caller_reach, has_span_count, needs_scope, scope_for, scope_view_for,
};
use crate::decision::read::RunView;

/// What a caller's reach depends on: the workspace, and the app in it (two workspaces may
/// each hold an app of one slug).
type ReachKey = (Uuid, Option<String>);

/// What a run's [`EntityScope`] depends on beyond the reach: the entities' binding, read
/// from the decision at its revision.
type ScopeKey = (ReachKey, Uuid, String);

/// `user`'s reach and entity scopes over the runs asked about, each looked up once. A lookup
/// that failed is kept too, so every run it would have answered is withheld alike.
///
/// Whether a scope covers a run ([`super::Coverage`]) is never kept: it depends on the
/// entities that run pinned, so one run's answer could show another's aggregates.
pub struct Scopes<'a, P: Principal> {
    db: &'a DatabaseConnection,
    org_id: Uuid,
    user: &'a P,
    places: &'a dyn EntityPlaces,
    reaches: BTreeMap<ReachKey, Result<Reach, String>>,
    scopes: BTreeMap<ScopeKey, Result<EntityScope, String>>,
}

impl<'a, P: Principal> Scopes<'a, P> {
    pub fn new(
        db: &'a DatabaseConnection,
        (org_id, user): (Uuid, &'a P),
        places: &'a dyn EntityPlaces,
    ) -> Self {
        Self {
            db,
            org_id,
            user,
            places,
            reaches: BTreeMap::new(),
            scopes: BTreeMap::new(),
        }
    }

    /// The entities of `run` the caller may see. `Err` when that cannot be told: show none.
    pub async fn of(&mut self, run: &decision_runs::Model) -> Result<EntityScope, String> {
        let reach = self.reach(run).await?;
        self.scope(run, &reach).await
    }

    /// Scope `view` of `run` to what the caller may see ([`super::scope_view`]). A view with
    /// nothing to scope asks nothing, and one with only its span count asks the reach alone.
    pub async fn view(
        &mut self,
        run: &decision_runs::Model,
        view: &mut RunView,
    ) -> Result<(), String> {
        if !has_span_count(view) && !needs_scope(view) {
            return Ok(());
        }
        let (places, reach) = (self.places, self.reach(run).await);
        let resolve = async |reach: &Reach| self.scope(run, reach).await;
        scope_view_for(run, view, places, reach, resolve).await
    }

    async fn reach(&mut self, run: &decision_runs::Model) -> Result<Reach, String> {
        let key = reach_key(run);
        if let Some(reach) = self.reaches.get(&key) {
            return reach.clone();
        }
        let at = (run.workspace_id, run.app_slug.as_deref());
        let apps = self.places.apps();
        let reach = caller_reach(apps, self.db, self.org_id, self.user, at).await;
        self.reaches.insert(key, reach.clone());
        reach
    }

    /// `run`'s scope for `reach`, the caller's reach on it ([`Self::reach`]).
    async fn scope(
        &mut self,
        run: &decision_runs::Model,
        reach: &Reach,
    ) -> Result<EntityScope, String> {
        let key = (reach_key(run), run.revision_id, run.decision_name.clone());
        if let Some(scope) = self.scopes.get(&key) {
            return scope.clone();
        }
        let scope = scope_for(self.db, self.org_id, run, reach, self.places).await;
        self.scopes.insert(key, scope.clone());
        scope
    }
}

fn reach_key(run: &decision_runs::Model) -> ReachKey {
    (run.workspace_id, run.app_slug.clone())
}
