//! Listing a workspace's decision runs: what `GET …/decisions/runs` (the IDE's Decisions
//! page) calls.
//!
//! The list holds the same runs the poll route would answer for, and no more
//! ([`super::read::may_see`]): every run for one who may publish decisions in the org, else
//! the runs open to an app the caller may open in the environment the run ran in (the app
//! that started it, or one that listed the decision when it started). Which apps the caller
//! may open is decided once per `(app, environment)` and applied in SQL, so pagination
//! counts only visible runs. Each row carries the run's lifecycle and, for an
//! `optimize`, its suggestion (the baseline's and the top candidate's parameters and the
//! top's paired comparison): an aggregate over every entity of the run, so it is withheld
//! from a narrowed caller exactly as the poll route withholds it ([`suggest`]).
//!
//! Beside the page: the per-status counts the filter chips show, the in-flight count against
//! the start route's cap, and the decisions compiled at the promoted revision the caller may
//! run, with the apps whose production build lists each (`null` when nothing is promoted).

use oxy_app_core::decision_ports::DecisionApps;
use std::collections::BTreeMap;

use entity::{decision_definitions, decision_runs};
use oxy_auth::types::AuthenticatedUser;
use oxy_server_authz::Caller;
use sea_orm::sea_query::{Condition, Expr};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, DbBackend, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, Statement,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::caps::ServerCaps;
use super::payload::RunEnvironment;
use super::reach::EntityPlaces;
use super::read::Progress;
use super::start::{count_in_flight, may_open, may_publish, promoted_revision};

mod suggest;

pub use suggest::Suggestion;

/// Every status a run row can hold, in lifecycle order.
pub const STATUSES: [&str; 6] = [
    "queued",
    "running",
    "done",
    "partial",
    "failed",
    "cancelled",
];
pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 200;

/// `?status=&decision=&limit=&offset=`. `status` is one status or a comma-separated list.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ListQuery {
    pub status: Option<String>,
    pub decision: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Internal(String),
}

fn internal(what: &'static str) -> impl Fn(DbErr) -> ListError {
    move |e| ListError::Internal(format!("{what}: {e}"))
}

/// One listed run.
#[derive(Debug, Serialize)]
pub struct RunListItem {
    pub run_id: Uuid,
    pub decision: String,
    pub app: Option<String>,
    pub environment: Option<String>,
    pub mode: String,
    pub status: String,
    pub progress: Progress,
    pub partial_reason: Option<String>,
    pub error: Option<String>,
    pub detail_status: Option<String>,
    /// Stored candidates, the baseline included. A count, not an aggregate.
    pub candidates: u64,
    /// An `optimize`'s best candidate against the baseline; `null` for any other mode, a run
    /// without results, and when withheld (`reach` says so).
    pub suggestion: Option<Suggestion>,
    /// Why `suggestion` was withheld, in words; `null` when it was not.
    pub reach: Option<String>,
    pub queued_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct InFlight {
    pub count: u64,
    pub max: u32,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct CompiledDecision {
    pub name: String,
    /// The apps whose production build lists the decision, by slug.
    pub apps: Vec<String>,
}

/// `GET …/decisions/runs`.
#[derive(Debug, Serialize)]
pub struct RunList {
    pub runs: Vec<RunListItem>,
    /// Visible runs matching the filters, over every page.
    pub total: u64,
    /// Visible runs per status, under the `decision` filter only (the chips' counts).
    pub counts: BTreeMap<String, u64>,
    pub in_flight: InFlight,
    /// `null` when the workspace has no promoted revision.
    pub decisions: Option<Vec<CompiledDecision>>,
}

/// The statuses `raw` names; `None` for every status. An unknown status is a bad request.
pub fn parse_statuses(raw: Option<&str>) -> Result<Option<Vec<String>>, ListError> {
    let Some(raw) = raw.map(str::trim).filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let wanted: Vec<String> = raw.split(',').map(|s| s.trim().to_string()).collect();
    match wanted.iter().find(|s| !STATUSES.contains(&s.as_str())) {
        Some(bad) => Err(ListError::BadRequest(format!(
            "unknown status `{bad}`; one of {}",
            STATUSES.join(", ")
        ))),
        None => Ok(Some(wanted)),
    }
}

pub fn clamp_limit(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

/// Which of the workspace's runs `caller` may see.
enum Visible {
    /// Every run: the caller may publish decisions in the org.
    All,
    /// The runs open to one of these `(app, environment)` pairs; never empty.
    Apps(Vec<(String, RunEnvironment)>),
    None,
}

/// What `caller` may see of the workspace's runs.
async fn visible(
    apps: &dyn oxy_app_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    caller: &Caller,
    org_id: Uuid,
    workspace_id: Uuid,
) -> Result<Visible, DbErr> {
    if may_publish(apps, db, caller, org_id).await {
        return Ok(Visible::All);
    }
    let mut pairs = Vec::new();
    for slug in named_apps(db, workspace_id).await? {
        for env in [RunEnvironment::Production, RunEnvironment::Staging] {
            if may_open(apps, db, caller, &slug, (workspace_id, env)).await? {
                pairs.push((slug.clone(), env));
            }
        }
    }
    Ok(match pairs.is_empty() {
        true => Visible::None,
        false => Visible::Apps(pairs),
    })
}

/// The apps the workspace's runs name: each run's starter and the apps that listed it
/// (`listed_apps`; on a run an earlier deploy queued, `apps` or `shares` in its request).
/// Only these can open a run, so only these are access-checked, however many apps the
/// workspace has. Reads the two narrow columns, and the request only of the unlisted rows
/// (`idx_decision_runs_unlisted`), never every run's request (review F12).
async fn named_apps(db: &DatabaseConnection, workspace_id: Uuid) -> Result<Vec<String>, DbErr> {
    const SQL: &str = "SELECT DISTINCT app FROM ( \
           SELECT app_slug AS app FROM decision_runs WHERE workspace_id = $1 \
           UNION \
           SELECT jsonb_array_elements_text(listed_apps) FROM decision_runs \
            WHERE workspace_id = $1 AND listed_apps IS NOT NULL \
           UNION \
           SELECT jsonb_array_elements( \
                    CASE WHEN jsonb_typeof(request -> 'apps') = 'array' THEN request -> 'apps' \
                         ELSE '[]'::jsonb END \
                    || CASE WHEN jsonb_typeof(request -> 'shares') = 'array' \
                            THEN request -> 'shares' ELSE '[]'::jsonb END \
                  ) ->> 'app' \
             FROM decision_runs WHERE workspace_id = $1 AND listed_apps IS NULL \
         ) named WHERE app IS NOT NULL ORDER BY app";
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            SQL,
            [workspace_id.into()],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get::<String>("", "app"))
        .collect()
}

/// A run open to `app`: started by it, or listed by it when it was queued (`listed_apps`,
/// GIN-indexed). A run an earlier deploy queued has no `listed_apps`; its request says
/// (`apps`, or `shares` from a still earlier build), read only on those rows (review F12).
fn open_to(app: &str) -> Condition {
    let listed = serde_json::json!([app]).to_string();
    let in_request = serde_json::json!([{ "app": app }]).to_string();
    let contains = |key: &str| {
        Expr::cust_with_values(
            format!("(request -> '{key}') @> CAST($1 AS jsonb)"),
            [in_request.clone()],
        )
    };
    let unlisted = Condition::all()
        .add(decision_runs::Column::ListedApps.is_null())
        .add(
            Condition::any()
                .add(contains("apps"))
                .add(contains("shares")),
        );
    Condition::any()
        .add(decision_runs::Column::AppSlug.eq(app))
        .add(Expr::cust_with_values(
            "listed_apps @> CAST($1 AS jsonb)",
            [listed],
        ))
        .add(unlisted)
}

/// The condition a run of one of `pairs` meets. `pairs` is never empty here.
fn in_pairs(pairs: &[(String, RunEnvironment)]) -> Condition {
    pairs.iter().fold(Condition::any(), |any, (app, env)| {
        let env = match env {
            RunEnvironment::Staging => {
                Condition::all().add(decision_runs::Column::Environment.eq("staging"))
            }
            RunEnvironment::Production => Condition::any()
                .add(decision_runs::Column::Environment.eq("production"))
                .add(decision_runs::Column::Environment.is_null()),
        };
        any.add(Condition::all().add(open_to(app)).add(env))
    })
}

/// Visible runs per status, under `decision` only.
async fn status_counts(
    db: &DatabaseConnection,
    base: Condition,
) -> Result<BTreeMap<String, u64>, DbErr> {
    let rows: Vec<(String, i64)> = decision_runs::Entity::find()
        .select_only()
        .column(decision_runs::Column::Status)
        .column_as(Expr::cust("COUNT(*)"), "n")
        .filter(base)
        .group_by(decision_runs::Column::Status)
        .into_tuple()
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(s, n)| (s, n.max(0) as u64))
        .collect())
}

/// The decisions compiled at the promoted revision that `caller` may run in production,
/// with the apps whose production build lists each; `None` with nothing promoted.
async fn compiled_decisions(
    apps: &dyn DecisionApps,
    db: &DatabaseConnection,
    caller: &Caller,
    org_id: Uuid,
    workspace_id: Uuid,
) -> Result<Option<Vec<CompiledDecision>>, DbErr> {
    let Some(revision) = promoted_revision(db, workspace_id).await? else {
        return Ok(None);
    };
    let rows = decision_definitions::Entity::find()
        .filter(decision_definitions::Column::RevisionId.eq(revision))
        .order_by_asc(decision_definitions::Column::Name)
        .all(db)
        .await?;
    let publisher = may_publish(apps, db, caller, org_id).await;
    let mut listings = apps
        .listings(db, workspace_id, RunEnvironment::Production.as_str())
        .await?;
    let mut open: BTreeMap<String, bool> = BTreeMap::new();
    let mut out = Vec::new();
    for row in rows {
        let listed: Vec<String> = (listings.remove(&row.name).unwrap_or_default())
            .into_iter()
            .map(|l| l.app)
            .collect();
        let mut may = publisher;
        for app in &listed {
            if may {
                break;
            }
            may = match open.get(app) {
                Some(may) => *may,
                None => {
                    let ok = may_open(
                        apps,
                        db,
                        caller,
                        app,
                        (workspace_id, RunEnvironment::Production),
                    )
                    .await?;
                    open.insert(app.clone(), ok);
                    ok
                }
            };
        }
        if may {
            out.push(CompiledDecision {
                name: row.name,
                apps: listed,
            });
        }
    }
    Ok(Some(out))
}

/// The workspace's runs in flight against its cap, lost runs closed first, as a poll closes
/// them (review I4).
async fn in_flight(db: &DatabaseConnection, workspace_id: Uuid) -> Result<InFlight, ListError> {
    super::reconcile::close_lost(db, workspace_id, None)
        .await
        .map_err(internal("close lost decision runs"))?;
    Ok(InFlight {
        count: count_in_flight(db, workspace_id)
            .await
            .map_err(|e| ListError::Internal(e.to_string()))?,
        max: ServerCaps::from_env().max_in_flight_per_workspace,
    })
}

/// The runs `filtered` matches, counted, and the page `q` asks for, newest first.
async fn page(
    db: &DatabaseConnection,
    filtered: Condition,
    q: &ListQuery,
) -> Result<(u64, Vec<decision_runs::Model>), ListError> {
    let select = decision_runs::Entity::find().filter(filtered);
    let total = select
        .clone()
        .count(db)
        .await
        .map_err(internal("count decision runs"))?;
    let rows = select
        .order_by_desc(decision_runs::Column::QueuedAt)
        .order_by_desc(decision_runs::Column::RunId)
        .offset(q.offset.unwrap_or(0))
        .limit(u64::from(clamp_limit(q.limit)))
        .all(db)
        .await
        .map_err(internal("list decision runs"))?;
    Ok((total, rows))
}

/// The workspace's runs the caller may see, under `decision` when one is named; `None` when
/// they may see none.
fn visible_runs(visible: Visible, workspace_id: Uuid, decision: Option<&str>) -> Option<Condition> {
    let mut base = Condition::all().add(decision_runs::Column::WorkspaceId.eq(workspace_id));
    match visible {
        Visible::All => {}
        Visible::Apps(pairs) => base = base.add(in_pairs(&pairs)),
        Visible::None => return None,
    }
    if let Some(name) = decision.filter(|n| !n.is_empty()) {
        base = base.add(decision_runs::Column::DecisionName.eq(name));
    }
    Some(base)
}

/// What the list route answers, for `user` in `org_id`.
pub async fn list_runs(
    db: &DatabaseConnection,
    user: &AuthenticatedUser,
    (org_id, workspace_id): (Uuid, Uuid),
    q: ListQuery,
    places: &dyn EntityPlaces,
) -> Result<RunList, ListError> {
    let statuses = parse_statuses(q.status.as_deref())?;
    let caller = Caller::from_user(user);
    let in_flight = in_flight(db, workspace_id).await?;
    let decisions = compiled_decisions(places.apps(), db, &caller, org_id, workspace_id)
        .await
        .map_err(internal("list compiled decisions"))?;
    let visible = visible(places.apps(), db, &caller, org_id, workspace_id)
        .await
        .map_err(internal("check access to the runs' apps"))?;
    let Some(base) = visible_runs(visible, workspace_id, q.decision.as_deref()) else {
        return Ok(RunList {
            runs: Vec::new(),
            total: 0,
            counts: BTreeMap::new(),
            in_flight,
            decisions,
        });
    };
    let counts = status_counts(db, base.clone())
        .await
        .map_err(internal("count decision runs"))?;
    let mut filtered = base;
    if let Some(statuses) = statuses {
        filtered = filtered.add(decision_runs::Column::Status.is_in(statuses));
    }
    let (total, rows) = page(db, filtered, &q).await?;
    let runs = suggest::items(db, org_id, user, rows, places).await?;
    Ok(RunList {
        runs,
        total,
        counts,
        in_flight,
        decisions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_list_statuses_parse_and_refuse_unknown_ones() {
        assert_eq!(parse_statuses(None).unwrap(), None);
        assert_eq!(parse_statuses(Some(" ")).unwrap(), None);
        assert_eq!(
            parse_statuses(Some("queued, running")).unwrap(),
            Some(vec!["queued".to_string(), "running".to_string()])
        );
        let Err(ListError::BadRequest(why)) = parse_statuses(Some("done,finished")) else {
            panic!("an unknown status is a bad request");
        };
        assert!(why.contains("finished"), "{why}");
    }

    #[test]
    fn decision_list_limit_is_clamped() {
        assert_eq!(clamp_limit(None), DEFAULT_LIMIT);
        assert_eq!(clamp_limit(Some(0)), 1);
        assert_eq!(clamp_limit(Some(10_000)), MAX_LIMIT);
    }
}
