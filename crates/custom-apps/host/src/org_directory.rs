//! The org directory `ctx.org.people()`, `ctx.org.places()` and
//! `ctx.org.assignments()` read: the people an app may name, the org's places and
//! the assignments held by somebody in the app's audience. A frontline device's
//! run reads a slice of the last two: its own location's (`org_places_at`,
//! `org_assignments_at`).
//!
//! Free functions on a database, an org and an app — not on the function host,
//! which needs a project context, connectors and a workspace to construct — so the
//! scoping rule, the part with a decision in it, can be driven against a real
//! database without standing up an isolate (`oxy-app`'s operating-graph and
//! frontline tests do).
//!
//! Up from `oxy_custom_apps::org_directory` (depth D5): it reads app-core's
//! `operating_graph`, and `oxy-custom-apps` no longer depends on
//! `oxy-surface-core`. The operating-graph tests reach it without the isolate.
//! Who is in an app's audience is notifications' rule, read through its
//! `AppNotifications` driver port (notifications contracts PR3).

use std::collections::{HashMap, HashSet};

use oxy_notifications_contracts::app::{AppAudience, AppNotifications};
use oxy_surface_core::operating_graph::dto::AssignmentRow;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// `ctx.org.places()`'s query. The org's whole registry, name-sorted, each
/// place with its hierarchy and what every integration calls it.
pub async fn org_places_directory(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<serde_json::Value, String> {
    let rows = oxy_surface_core::operating_graph::readers::location_rows(db, org_id)
        .await
        .map_err(|e| format!("ctx.org.places: {e}"))?;
    Ok(serde_json::json!({ "total": rows.len(), "places": rows }))
}

/// `ctx.org.assignments()`'s query: every assignment held by somebody in the
/// app's audience, with the names a screen shows.
pub async fn org_assignments_directory(
    (db, notifications): (
        &DatabaseConnection,
        &dyn AppNotifications<DatabaseConnection>,
    ),
    org_id: Uuid,
    app_id: Uuid,
) -> Result<serde_json::Value, String> {
    let audience = notifications.audience(db, org_id, app_id).await?.ids;
    let rows = audience_rows(all_assignments(db, org_id).await?, &audience, |_| true);
    Ok(serde_json::json!({ "total": rows.len(), "assignments": rows }))
}

/// `ctx.org.places()` for a frontline device at `location`: that place and its
/// ancestors (so a store can show its region), in the same shape and order as
/// [`org_places_directory`]. Never a sibling or a child. A location that is
/// not this org's answers no places.
pub async fn org_places_at(
    db: &DatabaseConnection,
    org_id: Uuid,
    location: Uuid,
) -> Result<serde_json::Value, String> {
    let rows = oxy_surface_core::operating_graph::readers::location_rows(db, org_id)
        .await
        .map_err(|e| format!("ctx.org.places: {e}"))?;
    let parents: HashMap<Uuid, Option<Uuid>> = rows.iter().map(|l| (l.id, l.parent_id)).collect();
    // Up the hierarchy from the device's place. Bounded by the org's place
    // count and a visited set, so a cycle in the data cannot loop.
    let mut line = HashSet::new();
    let mut at = Some(location);
    while let Some(id) = at {
        if !parents.contains_key(&id) || !line.insert(id) {
            break;
        }
        at = parents[&id];
    }
    let places: Vec<_> = rows.into_iter().filter(|l| line.contains(&l.id)).collect();
    Ok(serde_json::json!({ "total": places.len(), "places": places }))
}

/// `ctx.org.assignments()` for a frontline device at `location`: the
/// assignments held at that location, plus the org-wide ones (no location)
/// of people who also hold one there — everyone the kiosk at that location
/// admits, with every position they hold, so an approval checked on the till
/// gets the verdict a person's read would give. Nobody else's org-wide rows,
/// and no other location's. Then the app-audience filter a person's call
/// applies, and a supervisor is named only when they are in the audience and
/// rostered at the location too, so a row cannot name another store's
/// people.
pub async fn org_assignments_at(
    (db, notifications): (
        &DatabaseConnection,
        &dyn AppNotifications<DatabaseConnection>,
    ),
    org_id: Uuid,
    app_id: Uuid,
    location: Uuid,
) -> Result<serde_json::Value, String> {
    let audience = notifications.audience(db, org_id, app_id).await?.ids;
    // One read of the org's rows, narrowed here: "held at no location" is
    // not a filter `AssignmentsQuery` can express.
    let all = all_assignments(db, org_id).await?;
    let rostered: HashSet<Uuid> = all
        .iter()
        .filter(|a| a.location_id == Some(location))
        .map(|a| a.user_id)
        .collect();
    let here: Vec<AssignmentRow> = all
        .into_iter()
        .filter(|a| match a.location_id {
            Some(at) => at == location,
            None => rostered.contains(&a.user_id),
        })
        .collect();
    let rows = audience_rows(here, &audience, |s| rostered.contains(&s));
    Ok(serde_json::json!({ "total": rows.len(), "assignments": rows }))
}

/// Every assignment of the org, with the names a screen shows.
async fn all_assignments(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<Vec<AssignmentRow>, String> {
    use oxy_surface_core::operating_graph::dto::AssignmentsQuery;
    oxy_surface_core::operating_graph::readers::rows(db, org_id, &AssignmentsQuery::default())
        .await
        .map_err(|e| format!("ctx.org.assignments: {e}"))
}

/// `rows` held by somebody in `audience`. The supervisor is a person too. One
/// the app may not name — an area manager holding no grant on it, or one
/// `may_name` refuses — is withheld from the row, not the row from the app:
/// the assignment is still real.
fn audience_rows(
    rows: Vec<AssignmentRow>,
    audience: &HashSet<Uuid>,
    may_name: impl Fn(Uuid) -> bool,
) -> Vec<AssignmentRow> {
    rows.into_iter()
        .filter(|a| audience.contains(&a.user_id))
        .map(|mut a| {
            if a.supervisor_id
                .is_some_and(|s| !audience.contains(&s) || !may_name(s))
            {
                a.supervisor_id = None;
                a.supervisor_name = None;
            }
            a
        })
        .collect()
}

pub async fn org_directory(
    (db, notifications): (
        &DatabaseConnection,
        &dyn AppNotifications<DatabaseConnection>,
    ),
    org_id: Uuid,
    app_id: Uuid,
) -> Result<serde_json::Value, String> {
    use entity::{org_frontline_members, users};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

    // WHO is in the directory is `app_audience`'s decision — the one rule
    // `people()` and `assignments()` share. This function only decorates:
    // a name, an org role for a member, `kind` for both.
    let AppAudience {
        ids: audience,
        mut members,
    } = notifications.audience(db, org_id, app_id).await?;
    members.sort_by_key(|m| m.user_id);

    // The members' names, one batch; the membership rows came with the
    // audience, so `org_members` is read once.
    let member_ids: Vec<Uuid> = members.iter().map(|m| m.user_id).collect();
    let names: std::collections::HashMap<Uuid, String> = users::Entity::find()
        .filter(users::Column::Id.is_in(member_ids))
        .all(db)
        .await
        .map_err(|e| format!("ctx.org.people: {e}"))?
        .into_iter()
        .map(|u| (u.id, u.name))
        .collect();
    let mut people: Vec<serde_json::Value> = members
        .into_iter()
        .filter_map(|m| {
            // A membership whose user row is missing is data drift, not a
            // person. Dropped rather than emitted with a null name, because
            // a directory entry nobody can be is worse than a shorter list.
            let name = names.get(&m.user_id)?;
            Some(serde_json::json!({
                "id": m.user_id.to_string(),
                "name": name,
                "role": m.role,
                "kind": "member",
            }))
        })
        .collect();

    // Frontline workers: in the audience only with a grant on THIS app, which
    // is the reason two apps in one org see different frontline slices — a
    // grant is per-app — and the reason this is not a widening: every name
    // here belongs to somebody who can already use the app.
    let workers = org_frontline_members::Entity::find()
        .filter(org_frontline_members::Column::OrgId.eq(org_id))
        .find_also_related(users::Entity)
        .order_by_asc(org_frontline_members::Column::UserId)
        .all(db)
        .await
        .map_err(|e| format!("ctx.org.people: {e}"))?;
    people.extend(
        workers
            .into_iter()
            .filter(|(w, _)| audience.contains(&w.user_id))
            .filter_map(|(_, u)| {
                let u = u?;
                Some(serde_json::json!({
                    "id": u.id.to_string(),
                    "name": u.name,
                    // `role` is the org-membership vocabulary and a worker has
                    // none, so it is null rather than an invented "worker" that
                    // would sort beside owner/admin/member as if it were one.
                    // `kind` is where the distinction lives.
                    "role": serde_json::Value::Null,
                    "kind": "frontline",
                }))
            }),
    );

    Ok(serde_json::json!({ "people": people, "total": people.len() }))
}
