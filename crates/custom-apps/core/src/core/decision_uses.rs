//! `oxy-app.json`'s `decisions` block: the decisions an app uses, and the levers it owns.
//!
//! A decision belongs to no app. An app lists the ones it uses, and names the levers it
//! owns, the parameters whose live values only it may write:
//!
//! ```json
//! "decisions": {
//!   "ads_replenishment": { "levers": ["spend_scale", "pause_below_cover"] }
//! }
//! ```
//!
//! An app that lists a decision may start and read its runs (`ctx.math`), and whoever can
//! open the app may run it and see its runs. What an environment serves is what counts: the
//! manifest of the build each app's `production` (or `staging`) environment points at. A
//! lever has at most one owner per environment, checked when a build is published or
//! promoted ([`claim_conflicts`]).

use std::collections::{BTreeMap, BTreeSet};

use entity::{app_builds, app_environments, apps};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// One entry of the block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionUse {
    /// The parameters whose live values this app owns.
    #[serde(default)]
    pub levers: Vec<String>,
}

pub use oxy_decision_wire::listing::{Listing, owner_of};

/// A decision name as the compile boundary takes one: a letter, then letters, digits, `_`
/// or `-`.
fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The manifest's `decisions` block, checked: each key a decision name, each entry
/// `{ levers: [...] }` naming each lever once. No block is an empty map. Every problem is
/// listed.
pub fn parse(manifest: Option<&Value>) -> Result<BTreeMap<String, DecisionUse>, Vec<String>> {
    let Some(block) = manifest.and_then(|m| m.get("decisions")) else {
        return Ok(BTreeMap::new());
    };
    let Some(entries) = block.as_object() else {
        return Err(vec![
            "`decisions` must be an object: { \"<decision>\": { \"levers\": [...] } }".into(),
        ]);
    };
    let mut problems = vec![];
    let mut out = BTreeMap::new();
    for (name, entry) in entries {
        let at = format!("decisions.{name}");
        if !is_name(name) {
            problems.push(format!("{at}: `{name}` is not a decision name"));
            continue;
        }
        let used: DecisionUse = match serde_json::from_value(entry.clone()) {
            Ok(u) => u,
            Err(e) => {
                problems.push(format!("{at}: {e}"));
                continue;
            }
        };
        let mut seen = BTreeSet::new();
        for lever in &used.levers {
            if lever.is_empty() {
                problems.push(format!("{at}.levers: a lever name is empty"));
            } else if !seen.insert(lever) {
                problems.push(format!("{at}.levers: `{lever}` is listed twice"));
            }
        }
        out.insert(name.clone(), used);
    }
    match problems.is_empty() {
        true => Ok(out),
        false => Err(problems),
    }
}

/// Every app of the workspace with a build in `environment`, and that build's manifest
/// (`None` when it has none), by slug.
async fn served_manifests<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    environment: &str,
) -> Result<Vec<(apps::Model, Option<Value>)>, DbErr> {
    let all = apps::Entity::find()
        .filter(apps::Column::ProjectId.eq(project_id))
        .order_by_asc(apps::Column::Slug)
        .all(db)
        .await?;
    if all.is_empty() {
        return Ok(vec![]);
    }
    let pointers: BTreeMap<Uuid, Uuid> = app_environments::Entity::find()
        .filter(app_environments::Column::AppId.is_in(all.iter().map(|a| a.id)))
        .filter(app_environments::Column::Name.eq(environment))
        .all(db)
        .await?
        .into_iter()
        .filter_map(|e| Some((e.app_id, e.build_id?)))
        .collect();
    let builds: BTreeMap<Uuid, app_builds::Model> = app_builds::Entity::find()
        .filter(app_builds::Column::Id.is_in(pointers.values().copied()))
        .all(db)
        .await?
        .into_iter()
        .map(|b| (b.id, b))
        .collect();
    Ok(all
        .into_iter()
        .filter_map(|app| {
            let build = builds.get(pointers.get(&app.id)?)?;
            (build.app_id == app.id).then(|| (app, build.manifest_json.clone()))
        })
        .collect())
}

/// The apps of the workspace whose `environment` build lists `decision`, by slug. A
/// manifest that no longer parses lists nothing (publish refuses one).
pub async fn listing<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    environment: &str,
    decision: &str,
) -> Result<Vec<Listing>, DbErr> {
    Ok(listings(db, project_id, environment)
        .await?
        .remove(decision)
        .unwrap_or_default())
}

/// [`listing`] for every decision some app lists, by decision name.
pub async fn listings<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    environment: &str,
) -> Result<BTreeMap<String, Vec<Listing>>, DbErr> {
    let mut out: BTreeMap<String, Vec<Listing>> = BTreeMap::new();
    for (app, manifest) in served_manifests(db, project_id, environment).await? {
        let Ok(uses) = parse(manifest.as_ref()) else {
            continue;
        };
        for (decision, used) in uses {
            out.entry(decision).or_default().push(Listing {
                app: app.slug.clone(),
                levers: used.levers,
            });
        }
    }
    Ok(out)
}

/// The levers `uses` claims that another app's `environment` build already owns: one
/// message per clash, naming the owner. `app_id` is the app being published or promoted,
/// whose own current build does not count.
pub async fn claim_conflicts<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    app_id: Uuid,
    environment: &str,
    uses: &BTreeMap<String, DecisionUse>,
) -> Result<Vec<String>, DbErr> {
    if uses.values().all(|u| u.levers.is_empty()) {
        return Ok(vec![]);
    }
    let served = served_manifests(db, project_id, environment).await?;
    let mut clashes = vec![];
    for (other, manifest) in served.iter().filter(|(a, _)| a.id != app_id) {
        let Ok(theirs) = parse(manifest.as_ref()) else {
            continue;
        };
        for (decision, used) in uses {
            let Some(owned) = theirs.get(decision) else {
                continue;
            };
            for lever in used.levers.iter().filter(|l| owned.levers.contains(l)) {
                clashes.push(format!(
                    "decisions.{decision}: lever `{lever}` is already owned by app `{}` in \
                     {environment}; a lever has one owner",
                    other.slug
                ));
            }
        }
    }
    Ok(clashes)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn no_block_lists_nothing() {
        assert!(parse(None).unwrap().is_empty());
        assert!(parse(Some(&json!({ "slug": "a" }))).unwrap().is_empty());
    }

    #[test]
    fn a_block_lists_each_decision_and_its_levers() {
        let m = json!({ "decisions": {
            "ads_replenishment": { "levers": ["spend_scale", "pause_below_cover"] },
            "restock": {}
        }});
        let uses = parse(Some(&m)).unwrap();
        assert_eq!(
            uses["ads_replenishment"].levers,
            vec!["spend_scale", "pause_below_cover"]
        );
        assert!(uses["restock"].levers.is_empty());
    }

    #[test]
    fn every_problem_is_listed() {
        let m = json!({ "decisions": {
            "9bad": {},
            "dup": { "levers": ["a", "a", ""] },
            "typo": { "lever": ["a"] }
        }});
        let problems = parse(Some(&m)).unwrap_err();
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems[0].contains("not a decision name"));
        assert!(problems.iter().any(|p| p.contains("`a` is listed twice")));
        assert!(problems.iter().any(|p| p.contains("lever name is empty")));
        assert!(problems.iter().any(|p| p.contains("unknown field `lever`")));
        assert!(parse(Some(&json!({ "decisions": [] }))).is_err());
    }
}
