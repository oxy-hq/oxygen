//! Unit tests on the SQL `platform_usage_rollup` builds: the org fence, the
//! grouping, and the calls-are-not-runs rule. No database.

use super::*;

fn org_statements() -> Vec<String> {
    let mut all = vec![
        days_sql(
            Fence::Org,
            &mut org_values(30, Uuid::nil()),
            Window::Current,
        ),
        days_sql(Fence::Org, &mut org_values(30, Uuid::nil()), Window::Prior),
        by_model_sql(&mut org_values(30, Uuid::nil())),
        by_workspace_sql(&mut org_values(30, Uuid::nil())),
        by_surface_sql(&mut org_values(30, Uuid::nil())),
    ];
    all.shrink_to_fit();
    all
}

/// Each of the two meters reaches its org by a join and is fenced to the bound
/// `$2` there. A branch without the fence would answer every tenant's sandbox
/// or app spend under one org's name.
#[test]
fn both_meters_are_fenced_to_the_bound_org() {
    for sql in org_statements() {
        assert!(
            sql.contains("JOIN workspaces w ON u.workspace_id = w.id"),
            "{sql}"
        );
        assert!(sql.contains("AND w.org_id = $2"), "workspace branch: {sql}");
        assert!(sql.contains("JOIN apps a ON u.app_id = a.id"), "{sql}");
        assert!(sql.contains("AND a.org_id = $2"), "app branch: {sql}");
        assert!(
            !sql.contains(&Uuid::nil().to_string()),
            "id bound, not formatted: {sql}"
        );
    }
}

/// Pricing is per model, so every grouping keeps `model` in its `GROUP BY`.
#[test]
fn every_grouping_keeps_model() {
    for sql in org_statements()
        .into_iter()
        .chain([by_org_sql(None, &mut vec![30i32.into()])])
    {
        let group_by = sql.rsplit("GROUP BY ").next().expect("a GROUP BY");
        let group_by = group_by.split(" ORDER BY").next().unwrap_or(group_by);
        assert!(group_by.contains("model"), "model must survive: {sql}");
    }
}

/// These are calls: every statement projects a literal zero `run_count` and
/// the calls as `platform_calls`, so a call cannot raise a run count.
#[test]
fn calls_are_never_counted_as_runs() {
    for sql in org_statements() {
        assert!(sql.contains("0::bigint AS run_count"), "{sql}");
        assert!(
            sql.contains("SUM(calls)::bigint AS platform_calls")
                || sql.contains("SUM(pu.calls)::bigint AS platform_calls"),
            "{sql}"
        );
        assert!(
            !sql.contains("COUNT(*)"),
            "no row count stands in for runs: {sql}"
        );
    }
}

/// The surface is the table's own `source` for a platform row and
/// `custom_app` for an app row; a custom app's workspace bucket is one name.
#[test]
fn surface_and_workspace_buckets_name_their_origin() {
    let surface = by_surface_sql(&mut org_values(30, Uuid::nil()));
    assert!(surface.contains("u.source AS surface"), "{surface}");
    assert!(surface.contains("'custom_app'"), "{surface}");
    let ws = by_workspace_sql(&mut org_values(30, Uuid::nil()));
    assert!(
        ws.contains("COALESCE(pu.workspace_id::text, 'custom_apps') AS bucket"),
        "{ws}"
    );
}

/// A bounded grant's org list binds once per branch, after the window, as an
/// array; an unbounded reader gets no clause. `Some(&[])` still carries one,
/// which matches nothing, so an empty grant reads no spend rather than all.
#[test]
fn the_scope_fence_binds_per_branch_and_fails_closed() {
    let orgs = [Uuid::from_u128(1), Uuid::from_u128(2)];
    let mut values: Vec<sea_orm::Value> = vec![30i32.into()];
    let sql = days_sql(Fence::Scope(Some(&orgs)), &mut values, Window::Current);
    assert!(sql.contains("AND w.org_id = ANY($2)"), "{sql}");
    assert!(sql.contains("AND a.org_id = ANY($3)"), "{sql}");
    assert_eq!(values.len(), 3);

    let mut values: Vec<sea_orm::Value> = vec![30i32.into()];
    let sql = days_sql(Fence::Scope(Some(&[])), &mut values, Window::Current);
    assert!(
        sql.contains("= ANY($2)"),
        "an empty grant is a clause, not none: {sql}"
    );

    let mut values: Vec<sea_orm::Value> = vec![30i32.into()];
    let sql = days_sql(Fence::Scope(None), &mut values, Window::Current);
    assert!(!sql.contains("ANY("), "{sql}");
    assert_eq!(values.len(), 1);
}

/// The two windows tile: the prior one ends where the current one starts.
#[test]
fn the_prior_window_tiles_against_the_current_one() {
    let current = days_sql(Fence::Org, &mut org_values(7, Uuid::nil()), Window::Current);
    let prior = days_sql(Fence::Org, &mut org_values(7, Uuid::nil()), Window::Prior);
    assert!(current.contains("u.day >= (now() - make_interval(days => $1))::date"));
    assert!(!current.contains("$1 * 2"));
    assert!(prior.contains("make_interval(days => $1 * 2)"));
    assert!(prior.contains("u.day < (now() - make_interval(days => $1))::date"));
}

/// The platform leaderboard names the org by joining `organizations`.
#[test]
fn the_org_leaderboard_groups_by_org_and_model() {
    let sql = by_org_sql(None, &mut vec![30i32.into()]);
    assert!(
        sql.contains("JOIN organizations o ON pu.org_id = o.id"),
        "{sql}"
    );
    assert!(
        sql.contains("GROUP BY pu.org_id, o.name, o.slug, pu.model"),
        "{sql}"
    );
}

/// The fleet list reads the same two meters in its own row shape, for both
/// windows, so a row there and the org's Cost panel price one org one way.
#[test]
fn the_fleet_statement_is_fenced_and_counts_calls_not_runs() {
    let orgs = [Uuid::from_u128(1)];
    for window in [Window::Current, Window::Prior] {
        let mut values: Vec<sea_orm::Value> = vec![30i32.into()];
        let sql = fleet_sql(Some(&orgs), &mut values, window);
        assert!(sql.contains("AND w.org_id = ANY($2)"), "{sql}");
        assert!(sql.contains("AND a.org_id = ANY($3)"), "{sql}");
        assert!(sql.contains("0::bigint AS run_count"), "{sql}");
        assert!(sql.contains("0::bigint AS unattended_runs"), "{sql}");
        assert!(sql.contains("GROUP BY pu.org_id, pu.model"), "{sql}");
    }
}
