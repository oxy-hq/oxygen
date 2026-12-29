//! The runs of a group (a comparison's sides, a backtest series' windows) as one caller may
//! see them: the one path both read routes take.

use entity::decision_runs;
use oxy_access::Caller;
use oxy_authz::Principal;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::reach::{EntityPlaces, Scopes};
use super::read::{self, RunView};

/// The poll view of each of `runs`, in their order, scoped to `user`'s reach. `None`, the
/// caller's not found, when there are none or `user` may not see one of them: a group is
/// seen whole or not at all, checked before any view is read.
pub async fn views(
    db: &DatabaseConnection,
    (org_id, user): (Uuid, &impl Principal),
    runs: &[decision_runs::Model],
    places: &dyn EntityPlaces,
) -> Result<Option<Vec<RunView>>, String> {
    if runs.is_empty() {
        return Ok(None);
    }
    let caller = Caller::from_user(user);
    for run in runs {
        let seen = read::may_see(places.apps(), db, &caller, org_id, run).await;
        if !seen.map_err(|e| e.to_string())? {
            return Ok(None);
        }
    }
    let mut scopes = Scopes::new(db, (org_id, user), places);
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        let mut view = read::view(db, run).await.map_err(|e| e.to_string())?;
        scopes.view(run, &mut view).await?;
        out.push(view);
    }
    Ok(Some(out))
}
