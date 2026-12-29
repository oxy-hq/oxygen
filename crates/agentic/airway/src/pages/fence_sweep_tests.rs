use super::*;

fn owner(controls: bool, max_epoch: i64) -> OwnerFootprint {
    OwnerFootprint {
        controls,
        max_epoch,
    }
}

/// Nobody writes the schema: every row goes.
#[test]
fn no_live_owner_clears_every_row() {
    assert_eq!(decide(&[], false), Clear::All);
}

/// An app that took the slug and never moved the pipeline's epoch writes the
/// fence at 0 only: the rows above 0 are the dead app's.
#[test]
fn an_owner_that_never_moved_the_epoch_keeps_its_rows_at_zero() {
    assert_eq!(decide(&[owner(false, 0)], false), Clear::AboveEpochZero);
}

/// A reset or rewind, finished or not, or an epoch above 0: its fence may be
/// ahead of Postgres on purpose, so nothing goes.
#[test]
fn an_owner_that_moved_the_epoch_keeps_everything() {
    assert_eq!(decide(&[owner(true, 0)], false), Clear::Keep);
    assert_eq!(decide(&[owner(false, 2)], false), Clear::Keep);
    assert_eq!(
        decide(&[owner(false, 0), owner(true, 3)], false),
        Clear::Keep
    );
}

/// Another deleted app that wrote the schema and is inside its own grace
/// period: its fence may still guard a page of its, so nothing goes yet,
/// whoever else writes the schema.
#[test]
fn another_deleted_app_inside_its_grace_makes_the_sweep_wait() {
    assert_eq!(decide(&[], true), Clear::Wait);
    assert_eq!(decide(&[owner(false, 0)], true), Clear::Wait);
    assert_eq!(delete_sql("app_acme", "github", Clear::Wait), None);
    assert_eq!(matched(Clear::Wait, 3, 1), 0);
}

/// The prefix is Airway's: a table this lists is a fence table and nothing
/// else.
#[test]
fn the_prefix_is_airways_fence_table_name() {
    use airway::connector::destinations::airhouse::fence_table_name;
    assert_eq!(
        fence_table_name("github"),
        format!("{FENCE_TABLE_PREFIX}github")
    );
    assert_eq!(pipeline_of(&fence_table_name("github")), Some("github"));
    assert_eq!(pipeline_of("_aw_fence__"), None);
    assert_eq!(pipeline_of("_aw_pipeline_pages"), None);
}

/// The sweep reads the catalog, never creates or drops: the SQL it can send
/// is a list, a count and a delete, nothing else.
#[test]
fn the_sweep_lists_counts_and_deletes_rows_only() {
    assert_eq!(
        list_sql("app_acme"),
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = 'app_acme' AND starts_with(table_name, '_aw_fence__') \
         ORDER BY table_name"
    );
    assert_eq!(
        count_sql("app_acme", "github"),
        "SELECT CAST(count(*) AS VARCHAR), \
         CAST(count(CASE WHEN \"epoch\" > 0 THEN 1 END) AS VARCHAR) \
         FROM \"app_acme\".\"_aw_fence__github\""
    );
    assert_eq!(
        delete_sql("app_acme", "github", Clear::All).as_deref(),
        Some("DELETE FROM \"app_acme\".\"_aw_fence__github\"")
    );
    assert_eq!(
        delete_sql("app_acme", "github", Clear::AboveEpochZero).as_deref(),
        Some("DELETE FROM \"app_acme\".\"_aw_fence__github\" WHERE \"epoch\" > 0")
    );
    assert_eq!(delete_sql("app_acme", "github", Clear::Keep), None);
    for sql in [
        list_sql("app_acme"),
        count_sql("app_acme", "github"),
        delete_sql("app_acme", "github", Clear::All).unwrap(),
    ] {
        let upper = sql.to_ascii_uppercase();
        assert!(
            !upper.contains("DROP") && !upper.contains("CREATE"),
            "{sql}"
        );
    }
}

/// A name is quoted, never spliced: a pipeline or schema with a quote stays
/// one identifier or one literal.
#[test]
fn names_are_quoted() {
    assert_eq!(
        delete_sql("app_a", "x\"y", Clear::All).as_deref(),
        Some("DELETE FROM \"app_a\".\"_aw_fence__x\"\"y\"")
    );
    assert!(list_sql("app_'a").contains("'app_''a'"));
}

/// Only the rows the decision names are counted as deleted; a sweep that
/// matches none writes nothing.
#[test]
fn matched_counts_what_the_decision_deletes() {
    assert_eq!(matched(Clear::All, 3, 1), 3);
    assert_eq!(matched(Clear::AboveEpochZero, 3, 1), 1);
    assert_eq!(matched(Clear::Keep, 3, 1), 0);
}
