use std::collections::BTreeMap;

use super::*;

fn raise(resource: &str, epoch: i64) -> FenceRaise {
    FenceRaise {
        resource: resource.into(),
        epoch,
    }
}

/// The fence table's DDL is Airway's, column for column: whichever side
/// creates it first, the other's `IF NOT EXISTS` finds the same table.
#[test]
fn the_fence_ddl_is_airways() {
    let sql = raise_sql("app_acme", "github", &[raise("issues", 1)]);
    assert_eq!(sql.ddl[0], "CREATE SCHEMA IF NOT EXISTS \"app_acme\"");
    assert_eq!(
        sql.ddl[1],
        "CREATE TABLE IF NOT EXISTS \"app_acme\".\"_aw_fence__github\" \
         (\"resource\" TEXT, \"epoch\" BIGINT, \"stage_run\" TEXT, \"stage_seq\" BIGINT)"
    );
}

/// Delete first, then insert: the delete is what makes an overlapping page
/// conflict. The stage owner is cleared, and only a reset touches the ledger.
#[test]
fn the_raise_deletes_then_inserts_and_clears_the_stage_owner() {
    let written = BTreeMap::from([("comments".to_string(), 3), ("issues".to_string(), 2)]);
    let stmts = write_sql("app_acme", "github", &written, false);
    assert_eq!(
        stmts,
        vec![
            "DELETE FROM \"app_acme\".\"_aw_fence__github\" WHERE \"resource\" IN ('comments', 'issues')"
                .to_string(),
            "INSERT INTO \"app_acme\".\"_aw_fence__github\" VALUES ('comments', 3, NULL, NULL), \
             ('issues', 2, NULL, NULL)"
                .to_string(),
        ]
    );
    let reset = write_sql("app_acme", "github", &written, true);
    assert_eq!(
        reset.last().unwrap(),
        "DELETE FROM \"app_acme\".\"_aw_pipeline_pages\" WHERE \"pipeline\" = 'github'"
    );
}

/// The fence never goes down: a row already above the target keeps its
/// epoch, and a resource with no row is raised to its target.
#[test]
fn the_fence_never_goes_down() {
    let current = BTreeMap::from([("issues".to_string(), 5), ("comments".to_string(), 1)]);
    let got = raised_epochs(
        &[raise("issues", 3), raise("comments", 2), raise("labels", 1)],
        &current,
    );
    assert_eq!(
        got,
        BTreeMap::from([
            ("comments".to_string(), 2),
            ("issues".to_string(), 5),
            ("labels".to_string(), 1),
        ])
    );
}

#[test]
fn names_and_text_are_quoted() {
    assert_eq!(qid("a\"b"), "\"a\"\"b\"");
    assert_eq!(lit("o'k"), "'o''k'");
    assert!(is_conflict(
        "db error: Transaction conflict - attempting to delete from table"
    ));
    assert!(!is_conflict("permission denied"));
}
