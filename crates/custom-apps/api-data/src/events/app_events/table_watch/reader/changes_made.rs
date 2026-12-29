//! What a snapshot's recorded `changes_made` says it did
//! (`__ducklake_metadata_<catalog>.ducklake_snapshot_changes`), and the
//! tables a range of snapshots changed ([`changed_tables`]) for the read
//! plane's lake sweep.
//!
//! Per table, never per snapshot id: the platform writes the lake too (the
//! usage drain, the event log mirror), and a snapshot that only appended a
//! usage row must not read as a change to an app's tables.

use std::collections::BTreeSet;

use uuid::Uuid;

use super::{AirhouseTableReader, ReadError, catalog, quote};

/// Which snapshot kinds of `changes_made` (`inserted_into_table:3`,
/// `inlined_delete:3`, ...) change a table's rows.
const ROW_CHANGES: [&str; 4] = [
    "inserted_into_table",
    "deleted_from_table",
    "inlined_insert",
    "inlined_delete",
];

/// Kinds besides [`ROW_CHANGES`] that change what a read of the table with
/// that id returns: its shape, or its end. Compaction (`merge_adjacent`,
/// `rewrite_delete`, `inline_flush`, ...) is none of them.
const TABLE_CHANGES: [&str; 2] = ["altered_table", "dropped_table"];

/// The kind that names, by name, a table a snapshot created: after a
/// `CREATE OR REPLACE` the old name reads a new, empty table.
const CREATED_TABLE: &str = "created_table";

/// Split `changes_made` into its entries: commas separate them, except inside
/// the double quotes of a name (`created_table:"s"."a,b"`).
fn entries(changes_made: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in changes_made.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(&changes_made[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&changes_made[start..]);
    out
}

/// Whether a snapshot's recorded `changes_made` inserts into or deletes from
/// the table with id `table_id`. Compaction (`merge_adjacent`,
/// `rewrite_delete`, `inline_flush`, ...) and DDL are not row changes.
pub fn changes_rows_of(changes_made: &str, table_id: i64) -> bool {
    entries(changes_made).into_iter().any(|entry| {
        entry.split_once(':').is_some_and(|(kind, id)| {
            ROW_CHANGES.contains(&kind) && id.trim().parse::<i64>() == Ok(table_id)
        })
    })
}

/// The tables some snapshots changed: by catalog id, and by name for the ones
/// they created.
#[derive(Debug, Default, PartialEq, Eq)]
struct Touched {
    ids: BTreeSet<i64>,
    named: BTreeSet<(String, String)>,
}

/// Add what one snapshot's `changes_made` changed to `into`.
fn touch(changes_made: &str, into: &mut Touched) {
    for entry in entries(changes_made) {
        let Some((kind, rest)) = entry.split_once(':') else {
            continue;
        };
        if ROW_CHANGES.contains(&kind) || TABLE_CHANGES.contains(&kind) {
            if let Ok(id) = rest.trim().parse::<i64>() {
                into.ids.insert(id);
            }
        } else if kind == CREATED_TABLE
            && let Some(name) = quoted_pair(rest)
        {
            into.named.insert(name);
        }
    }
}

/// `"schema"."table"` as its two names; a doubled quote is one quote.
fn quoted_pair(text: &str) -> Option<(String, String)> {
    let (schema, rest) = quoted(text.trim())?;
    let (table, rest) = quoted(rest.strip_prefix('.')?)?;
    rest.is_empty().then_some((schema, table))
}

/// One leading double-quoted name, and what follows its closing quote.
fn quoted(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let mut name = String::new();
    let mut chars = body.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '"' {
            name.push(c);
        } else if chars.next_if(|(_, next)| *next == '"').is_some() {
            name.push('"');
        } else {
            return Some((name, &body[i + 1..]));
        }
    }
    None
}

/// `super::TableReader::changed_tables` on Airhouse: the snapshots' recorded
/// changes, then the names the changed ids had (a dropped table's too).
pub(super) async fn changed_tables(
    reader: &AirhouseTableReader,
    workspace_id: Uuid,
    after: i64,
    upto: i64,
) -> Result<Vec<(String, String)>, ReadError> {
    let meta = quote(&format!("__ducklake_metadata_{}", catalog()));
    let made = reader
        .run(
            workspace_id,
            &format!(
                "SELECT changes_made FROM {meta}.ducklake_snapshot_changes \
                 WHERE snapshot_id > {after} AND snapshot_id <= {upto}"
            ),
        )
        .await?;
    let mut touched = Touched::default();
    for changes in made.iter().filter_map(|r| r.first()?.as_deref()) {
        touch(changes, &mut touched);
    }
    let mut tables = touched.named;
    if !touched.ids.is_empty() {
        let ids: Vec<String> = touched.ids.iter().map(i64::to_string).collect();
        let names = reader
            .run(
                workspace_id,
                &format!(
                    "SELECT s.schema_name, t.table_name FROM {meta}.ducklake_table t \
                     JOIN {meta}.ducklake_schema s ON s.schema_id = t.schema_id \
                     WHERE t.table_id IN ({})",
                    ids.join(", ")
                ),
            )
            .await?;
        tables.extend(
            names
                .into_iter()
                .filter_map(|r| Some((r.first()?.clone()?, r.get(1)?.clone()?))),
        );
    }
    Ok(tables.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touched(made: &[&str]) -> Touched {
        let mut t = Touched::default();
        for m in made {
            touch(m, &mut t);
        }
        t
    }

    /// Rows, shape and end count, by id; compaction does not; a created table
    /// counts by name.
    #[test]
    fn a_table_changes_by_its_rows_its_shape_or_its_end() {
        let t = touched(&[
            "inserted_into_table:3,inlined_delete:4",
            "altered_table:5",
            "dropped_table:6",
            "merge_adjacent:7,rewrite_delete:8,inline_flush:9",
            "created_table:\"sales\".\"orders\"",
            "created_schema:\"sales\"",
        ]);
        assert_eq!(t.ids, BTreeSet::from([3, 4, 5, 6]));
        assert_eq!(
            t.named,
            BTreeSet::from([("sales".to_string(), "orders".to_string())])
        );
    }

    /// A pipeline page that migrates its tables (Airconductor pipelines
    /// design §7) commits DDL-only snapshots: they wake no watch on the
    /// table, which only a row change does. Its row snapshot still does.
    #[test]
    fn a_pages_ddl_snapshot_wakes_no_watch() {
        for ddl in [
            "altered_table:5",
            "created_table:\"app_x\".\"issues\"",
            "created_schema:\"app_x_raw\",created_table:\"app_x_raw\".\"issues\"",
            "dropped_table:5",
            "merge_adjacent:5,rewrite_delete:5",
        ] {
            assert!(!changes_rows_of(ddl, 5), "{ddl}");
        }
        assert!(changes_rows_of("altered_table:5,inserted_into_table:5", 5));
        assert!(changes_rows_of("inlined_insert:5", 5));
        assert!(!changes_rows_of("inserted_into_table:6", 5));
    }

    /// A quoted name keeps its commas, dots and doubled quotes.
    #[test]
    fn a_created_name_is_read_whole() {
        assert_eq!(
            quoted_pair("\"s.x\".\"a,\"\"b\""),
            Some(("s.x".to_string(), "a,\"b".to_string()))
        );
        let t = touched(&["created_table:\"s\".\"a,b\",inserted_into_table:2"]);
        assert_eq!(t.ids, BTreeSet::from([2]));
        assert!(t.named.contains(&("s".to_string(), "a,b".to_string())));
        for bad in ["\"s\"", "s.t", "\"s\".\"t\"x", "\"s\".\"t"] {
            assert_eq!(quoted_pair(bad), None, "{bad}");
        }
    }
}
