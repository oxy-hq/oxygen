//! Join-key detection over a fetched schema, shared by every backend's
//! `introspect_schema`.
//!
//! The rule is unchanged from the seven copies this replaces: a column whose
//! name ends in `_id` and appears in two tables is a candidate join between
//! them. What is new is the bound, and the bound is the fix.
//!
//! **Pairing is quadratic in the tables that share a column.** A column held
//! by `n` tables yields `n·(n−1)/2` pairs, each three owned `String`s. A
//! tenant-wide key (`org_id`, `workspace_id`) sitting on a few thousand tables
//! is millions of tuples, gigabytes of heap, built before the first query on
//! a new connection. Staging's canary workspace has 103k columns in Airhouse;
//! every cold connection to it OOMKilled the serve pod (1Gi) and the worker
//! (2Gi) within a second of the schema fetch, and the ALB answered the
//! in-flight `POST /api/projects/{id}/query?refresh=1` with its own 502.
//!
//! A column that many tables share is also no signal: it says "everything
//! joins to everything", which is what the catalog would print to the agent,
//! pair by pair. So a column shared by more than [`MAX_TABLES_PER_KEY`]
//! tables is skipped, and the whole list is capped at [`MAX_JOIN_KEYS`]
//! regardless. Columns and tables are visited in sorted order, so the pairs
//! kept under the cap are the same on every connection (the `HashMap` walk
//! they replace was not).

use std::collections::BTreeMap;

use crate::connector::SchemaTableInfo;

/// A column on more tables than this is a tenant-wide key, not a join hint;
/// it is skipped. 64 tables is at most 2,016 pairs for one column.
pub const MAX_TABLES_PER_KEY: usize = 64;

/// Ceiling on the pairs returned for one schema, however many columns qualify.
pub const MAX_JOIN_KEYS: usize = 10_000;

/// Auto-detect join keys: any column ending in `_id` shared across two tables,
/// as `(table_a, table_b, column)`, bounded as the module docs describe.
pub fn detect_join_keys(tables: &[SchemaTableInfo]) -> Vec<(String, String, String)> {
    let mut keys = Vec::new();
    for (col, mut tbs) in tables_by_id_column(tables) {
        if tbs.len() > MAX_TABLES_PER_KEY {
            continue;
        }
        tbs.sort_unstable();
        if !push_pairs(&mut keys, col, &tbs) {
            break;
        }
    }
    keys
}

/// Every `_id` column name, with the tables that hold it, in name order.
fn tables_by_id_column(tables: &[SchemaTableInfo]) -> BTreeMap<&str, Vec<&str>> {
    let mut col_to_tables: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for t in tables {
        for c in t.columns.iter().filter(|c| c.name.ends_with("_id")) {
            col_to_tables
                .entry(c.name.as_str())
                .or_default()
                .push(t.name.as_str());
        }
    }
    col_to_tables
}

/// Push every pair of `tbs` joined on `col`; false once [`MAX_JOIN_KEYS`] is reached.
fn push_pairs(keys: &mut Vec<(String, String, String)>, col: &str, tbs: &[&str]) -> bool {
    for (i, a) in tbs.iter().enumerate() {
        for b in &tbs[i + 1..] {
            if keys.len() >= MAX_JOIN_KEYS {
                return false;
            }
            keys.push((a.to_string(), b.to_string(), col.to_string()));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector::SchemaColumnInfo;

    fn table(name: &str, columns: &[&str]) -> SchemaTableInfo {
        SchemaTableInfo {
            name: name.to_string(),
            columns: columns
                .iter()
                .map(|c| SchemaColumnInfo {
                    name: c.to_string(),
                    data_type: "VARCHAR".to_string(),
                    min: None,
                    max: None,
                    sample_values: vec![],
                })
                .collect(),
        }
    }

    #[test]
    fn a_shared_id_column_pairs_its_tables() {
        let tables = vec![
            table("orders", &["order_id", "customer_id", "total"]),
            table("customers", &["customer_id", "name"]),
            table("payments", &["order_id", "amount"]),
        ];
        let mut keys = detect_join_keys(&tables);
        keys.sort();
        assert_eq!(
            keys,
            vec![
                ("customers".into(), "orders".into(), "customer_id".into()),
                ("orders".into(), "payments".into(), "order_id".into()),
            ]
        );
    }

    #[test]
    fn a_column_on_one_table_or_not_ending_in_id_is_no_key() {
        let tables = vec![table("a", &["only_here_id", "name"]), table("b", &["name"])];
        assert!(detect_join_keys(&tables).is_empty());
    }

    /// The staging OOM: a tenant-wide key on thousands of tables. Unbounded,
    /// 4,000 tables sharing `org_id` is 7,998,000 pairs (about 2 GB of
    /// `String`s); bounded, the column says nothing and is skipped.
    #[test]
    fn a_tenant_wide_key_on_thousands_of_tables_is_skipped() {
        let tables: Vec<_> = (0..4_000)
            .map(|i| table(&format!("t{i}"), &["org_id", "value"]))
            .collect();
        assert!(detect_join_keys(&tables).is_empty());
    }

    #[test]
    fn a_column_at_the_per_key_limit_still_pairs() {
        let tables: Vec<_> = (0..MAX_TABLES_PER_KEY)
            .map(|i| table(&format!("t{i:03}"), &["store_id"]))
            .collect();
        let n = MAX_TABLES_PER_KEY;
        assert_eq!(detect_join_keys(&tables).len(), n * (n - 1) / 2);
    }

    /// Many columns each under the per-key limit can still add up; the total
    /// is capped, and the pairs kept are the same on every call.
    #[test]
    fn the_total_is_capped_and_stable() {
        let columns: Vec<String> = (0..200).map(|c| format!("k{c:03}_id")).collect();
        let column_refs: Vec<&str> = columns.iter().map(String::as_str).collect();
        let tables: Vec<_> = (0..MAX_TABLES_PER_KEY)
            .map(|i| table(&format!("t{i:03}"), &column_refs))
            .collect();
        let first = detect_join_keys(&tables);
        assert_eq!(first.len(), MAX_JOIN_KEYS);
        let mut reversed = tables.clone();
        reversed.reverse();
        assert_eq!(detect_join_keys(&reversed), first);
    }
}
