//! The seed's manifest: every demo surface, what backs it, and how to tell the
//! seed filled it. `oxy dev seed --check` runs it ([`run_check`]) and
//! `scripts/crabbox/run-app.sh` and the `custom-app-console` CI bucket print it.
//!
//! It is the honest record of what a box can and cannot show. A surface is one of:
//!
//! - **seeded**: a row-count query that must return more than zero after
//!   `oxy dev seed --fixtures`. An empty one means the seed is broken, which
//!   is a correctness failure, and `--check` exits non-zero.
//! - **not seeded**: a line saying why (needs an org OLTP store, a model key,
//!   ClickHouse...). It never fails the check, and is how a page the seed
//!   does not fill stays visible instead of silently blank.
//!
//! **Adding a page or a panel**: add rows for it to the seed and a [`Surface`]
//! here, or a `not_seeded` line saying why. Nothing fails a PR for skipping
//! this; the check fails only when a surface listed as seeded is empty.

use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};

/// How the seed fills a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A `SELECT count(*) ...` that must be above zero after the seed.
    Count(&'static str),
    /// The seed leaves it empty, and why.
    NotSeeded(&'static str),
}

/// One demo surface: a page or panel a visitor opens.
#[derive(Debug, Clone, Copy)]
pub struct Surface {
    pub name: &'static str,
    /// The table or store behind it.
    pub store: &'static str,
    pub source: Source,
}

const fn seeded(name: &'static str, store: &'static str, query: &'static str) -> Surface {
    Surface {
        name,
        store,
        source: Source::Count(query),
    }
}

const fn not_seeded(name: &'static str, store: &'static str, why: &'static str) -> Surface {
    Surface {
        name,
        store,
        source: Source::NotSeeded(why),
    }
}

/// Every demo surface. Keep the seeded ones to a single `SELECT count(*)`:
/// the integration test runs each against the migrated schema.
pub const SURFACES: &[Surface] = &[
    seeded(
        "Orgs and partners",
        "organizations",
        "SELECT count(*) FROM organizations WHERE slug <> 'local'",
    ),
    seeded(
        "People and org teams",
        "org_members, org_teams",
        "SELECT count(*) FROM org_teams",
    ),
    seeded(
        "Platform staff (admin console access)",
        "app_admins",
        "SELECT count(*) FROM app_admins",
    ),
    seeded(
        "Workspaces",
        "workspaces",
        "SELECT count(*) FROM workspaces",
    ),
    seeded(
        "/ide files and compiled model",
        "revisions",
        "SELECT count(*) FROM revisions",
    ),
    seeded(
        "Home and Chat, staff and Demo workspace",
        "threads",
        "SELECT count(*) FROM threads t JOIN workspaces w ON w.id = t.project_id \
         JOIN organizations o ON o.id = w.org_id WHERE o.slug = 'local'",
    ),
    seeded(
        "Home and Chat, Acme personas",
        "threads",
        "SELECT count(*) FROM threads t JOIN workspaces w ON w.id = t.project_id \
         JOIN organizations o ON o.id = w.org_id WHERE o.slug = 'acme'",
    ),
    seeded("Custom apps list", "apps", "SELECT count(*) FROM apps"),
    seeded(
        "App console: settings and storage",
        "app_storage_usage",
        "SELECT count(*) FROM app_storage_usage",
    ),
    seeded(
        "App console: releases (pulse-demo)",
        "app_builds",
        "SELECT count(*) FROM app_builds b JOIN apps a ON a.id = b.app_id WHERE a.slug = 'pulse-demo'",
    ),
    seeded(
        "App console: overview and functions (pulse-demo)",
        "app_function_invocations",
        "SELECT count(*) FROM app_function_invocations i JOIN apps a ON a.id = i.app_id \
         WHERE a.slug = 'pulse-demo'",
    ),
    not_seeded(
        "App console: web vitals and activity (pulse-demo)",
        "custom_app_event",
        "the fixture writes them, but the usage tables are read only through usage_reads, which a count here must not bypass",
    ),
    seeded(
        "Audit trail (pulse-demo releases)",
        "audit_events",
        "SELECT count(*) FROM audit_events",
    ),
    seeded(
        "Insights Inbox (anomalies)",
        "metric_anomalies",
        "SELECT count(*) FROM metric_anomalies",
    ),
    not_seeded(
        "Experiments",
        "experiments, experiment_results",
        "scripts/seed-experiment-report.sh seeds one against a running server",
    ),
    not_seeded(
        "Access tokens",
        "api_tokens",
        "a token is minted by a person, with a secret shown once",
    ),
    not_seeded(
        "Notifications",
        "notifications and the org OLTP store",
        "needs an org OLTP store, which the demo orgs do not have",
    ),
    not_seeded(
        "App console: Data tab and records",
        "the org OLTP store",
        "needs an org OLTP store",
    ),
    seeded(
        "App console: model calls",
        "app_llm_usage_daily",
        "SELECT count(*) FROM app_llm_usage_daily u JOIN apps a ON a.id = u.app_id \
         WHERE a.slug IN ('oxy-starter', 'oxy-starter-private')",
    ),
    not_seeded(
        "Chat runs and agents",
        "a model provider",
        "needs a model key; a box holds none",
    ),
    not_seeded(
        "Traces console",
        "ClickHouse",
        "needs ClickHouse, which is not started",
    ),
    not_seeded(
        "SQL client and warehouse data (oxymart, orders)",
        "the workspace's Airhouse",
        "lives in Airhouse, not Postgres: needs an Airhouse: `just up` starts one; on a Crabbox box set OXY_BOX_AIRHOUSE=1 (up.sh --airhouse)",
    ),
    not_seeded(
        "Documents, frontline, kiosks, cameras",
        "their own tables",
        "no demo data yet",
    ),
];

/// What one surface came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Rows(i64),
    Empty,
    NotSeeded(&'static str),
    /// The query failed (a table that does not exist, say): the manifest or the
    /// schema is wrong, so it counts as a failure.
    Error(String),
}

impl Verdict {
    fn is_failure(&self) -> bool {
        matches!(self, Verdict::Empty | Verdict::Error(_))
    }
}

/// Run every surface's query.
pub async fn evaluate<'a>(
    conn: &DatabaseConnection,
    surfaces: &'a [Surface],
) -> Vec<(&'a Surface, Verdict)> {
    let mut out = Vec::with_capacity(surfaces.len());
    for surface in surfaces {
        let verdict = match surface.source {
            Source::NotSeeded(why) => Verdict::NotSeeded(why),
            Source::Count(sql) => match count(conn, sql).await {
                Ok(0) => Verdict::Empty,
                Ok(n) => Verdict::Rows(n),
                Err(e) => Verdict::Error(e),
            },
        };
        out.push((surface, verdict));
    }
    out
}

async fn count(conn: &DatabaseConnection, sql: &str) -> Result<i64, String> {
    let row = conn
        .query_one_raw(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "the query returned no row".to_string())?;
    row.try_get_by_index::<i64>(0).map_err(|e| e.to_string())
}

/// The table `--check` prints: surface, rows, and `ok`, `EMPTY` or `not seeded (why)`.
/// The second value is whether every seeded surface has rows.
pub fn render(results: &[(&Surface, Verdict)]) -> (String, bool) {
    let width = results.iter().map(|(s, _)| s.name.len()).max().unwrap_or(0);
    let mut out = format!("{:<width$}  {:>6}  status\n", "surface", "rows");
    let mut all_ok = true;
    for (surface, verdict) in results {
        let (rows, status) = match verdict {
            Verdict::Rows(n) => (n.to_string(), "ok".to_string()),
            Verdict::Empty => ("0".to_string(), "EMPTY".to_string()),
            Verdict::NotSeeded(why) => ("-".to_string(), format!("not seeded ({why})")),
            Verdict::Error(e) => ("?".to_string(), format!("ERROR ({e})")),
        };
        all_ok &= !verdict.is_failure();
        out.push_str(&format!("{:<width$}  {rows:>6}  {status}\n", surface.name));
    }
    (out, all_ok)
}

/// `oxy dev seed --check`: print the table, and fail when a surface the manifest
/// says is seeded has no rows.
pub async fn run_check() -> Result<(), OxyError> {
    let conn = establish_connection().await?;
    let results = evaluate(&conn, SURFACES).await;
    let (table, ok) = render(&results);
    print!("{table}");
    if ok {
        println!("{} every seeded surface has rows", "✅".success());
        Ok(())
    } else {
        Err(OxyError::RuntimeError(
            "seed check: a surface the seed fills is empty (EMPTY or ERROR above); \
             run `oxy dev seed --fixtures`, or fix the seed"
                .to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_unique_and_every_not_seeded_line_gives_a_reason() {
        let names: HashSet<_> = SURFACES.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), SURFACES.len(), "duplicate surface name");
        for s in SURFACES {
            if let Source::NotSeeded(why) = s.source {
                assert!(why.len() > 8, "{}: say why it is not seeded", s.name);
            }
        }
    }

    #[test]
    fn every_seeded_query_is_one_count() {
        for s in SURFACES {
            if let Source::Count(sql) = s.source {
                assert!(
                    sql.starts_with("SELECT count(*) FROM "),
                    "{}: a seeded surface is a single SELECT count(*): {sql}",
                    s.name
                );
                assert!(!sql.contains(';'), "{}: one statement", s.name);
            }
        }
    }

    #[test]
    fn a_not_seeded_line_never_fails_and_an_empty_seeded_one_does() {
        let seeded_surface = Surface {
            name: "a",
            store: "t",
            source: Source::Count("SELECT count(*) FROM t"),
        };
        let skipped = Surface {
            name: "b",
            store: "t",
            source: Source::NotSeeded("needs a key"),
        };
        let (table, ok) = render(&[
            (&seeded_surface, Verdict::Rows(3)),
            (&skipped, Verdict::NotSeeded("needs a key")),
        ]);
        assert!(ok);
        assert!(table.contains("not seeded (needs a key)"), "{table}");
        let (table, ok) = render(&[(&seeded_surface, Verdict::Empty)]);
        assert!(!ok);
        assert!(table.contains("EMPTY"), "{table}");
        let (_, ok) = render(&[(&seeded_surface, Verdict::Error("no table".into()))]);
        assert!(!ok);
    }
}
