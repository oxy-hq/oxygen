//! Step 5 of a page (pipelines design §5.2): the source's records become
//! tables, and the resource's schema learns them.
//!
//! The root table takes the manifest resource's hints. A child table (a
//! nested array) takes hints from its root's disposition, as Airway's own
//! pipeline gives them:
//!
//! | root | child |
//! | --- | --- |
//! | `append` | `append` (Airway's default) |
//! | `replace` | `replace`: the run's stage holds it with its root (§5.3) |
//! | `merge`, `replace_by_parent` | `replace_by_parent` on the root's key, propagated to every child row |
//!
//! **The propagated key.** A `merge` root replaces its own row, but nothing
//! says "and drop this parent's old children", so a child would append for
//! ever. The root's primary-key columns are copied onto every descendant row
//! as `_aw_root_key_<column>`, and the child is replaced per root on those
//! columns. Airway does this only for the sources that declare a key
//! propagation; a manifest pipeline always does it for a keyed root
//! *(my call: the `_aw_root_key_` prefix keeps the copy from meeting a column
//! of the child's own)*.
//!
//! `replacing` is refused at publish (its fold is not fenced yet, §5.7), so it
//! never reaches here.

use std::collections::HashMap;

use agentic_core::pipeline_manifest::{Disposition, ResourceSpec};
use airway::Schema;
use airway::normalizer::relational::{KeyPropagation, NormalizedOutput, RelationalNormalizer};
use airway::schema::inference::update_schema;
use airway::types::{ColumnHints, DataType, Record, TableHints, WriteDisposition};

use super::limits::PageRefused;

/// What a child row's copy of root key column `column` is called.
pub fn root_key_column(column: &str) -> String {
    format!("_aw_root_key_{column}")
}

/// Airway's disposition for a manifest one.
pub fn write_disposition(d: Disposition) -> WriteDisposition {
    match d {
        Disposition::Append => WriteDisposition::Append,
        Disposition::Replace => WriteDisposition::Replace,
        Disposition::Merge => WriteDisposition::Merge,
        Disposition::ReplaceByParent => WriteDisposition::ReplaceByParent,
        Disposition::Replacing => WriteDisposition::Replacing,
    }
}

/// A manifest column type as Airway's: `text`, `double`, `bool`, `timestamp`,
/// `date`, `time`, `big_int`, `binary`, `json` or `wei`.
pub fn data_type(name: &str) -> Option<DataType> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
}

/// The root table's hints, from the manifest resource.
pub fn root_hints(spec: &ResourceSpec) -> Result<TableHints, PageRefused> {
    let mut columns = HashMap::new();
    for (name, col) in &spec.columns {
        let Some(type_name) = col.data_type.as_deref() else {
            continue;
        };
        let Some(data_type) = data_type(type_name) else {
            return Err(PageRefused {
                code: "column_type_unknown",
                message: format!(
                    "column {name:?} names type {type_name:?}, which Airway does not know"
                ),
            });
        };
        columns.insert(
            name.clone(),
            ColumnHints {
                data_type: Some(data_type),
                ..ColumnHints::default()
            },
        );
    }
    Ok(TableHints {
        write_disposition: Some(write_disposition(spec.disposition)),
        version_column: spec.version_column.clone(),
        business_column: spec.business_column.clone(),
        primary_key: spec.primary_key.clone(),
        merge_key: spec.merge_key.clone(),
        columns,
        ..TableHints::default()
    })
}

/// Whether the root's key is copied onto its children (a `merge` or a
/// `replace_by_parent` root with a primary key).
fn propagates_key(spec: &ResourceSpec) -> bool {
    matches!(
        spec.disposition,
        Disposition::Merge | Disposition::ReplaceByParent
    ) && !spec.primary_key().is_empty()
}

/// A child table's hints, from its root's disposition (the module's table).
/// `None` keeps Airway's default, `append`.
pub fn child_hints(spec: &ResourceSpec) -> Option<TableHints> {
    match spec.disposition {
        Disposition::Replace => Some(TableHints {
            write_disposition: Some(WriteDisposition::Replace),
            ..TableHints::default()
        }),
        _ if propagates_key(spec) => Some(TableHints {
            write_disposition: Some(WriteDisposition::ReplaceByParent),
            merge_key: Some(
                spec.primary_key()
                    .iter()
                    .map(|c| root_key_column(c))
                    .collect(),
            ),
            ..TableHints::default()
        }),
        _ => None,
    }
}

/// One resource's page, normalized.
pub struct Normalized {
    pub tables: NormalizedOutput,
    /// The resource's schema after this page: what it was, plus what the page
    /// adds. Only the resource's own tables.
    pub schema: Schema,
}

/// Normalize `records` of `resource` under `load_id`, and update its
/// `schema` (`None`: the resource has none yet) with the hints the module
/// describes. Every table this makes records `resource` as its root.
pub fn normalize(
    resource: &str,
    spec: &ResourceSpec,
    records: Vec<Record>,
    load_id: &str,
    schema: Option<Schema>,
) -> Result<Normalized, PageRefused> {
    let normalizer = RelationalNormalizer::default();
    let mut propagation = KeyPropagation::new();
    if propagates_key(spec) {
        propagation.insert(
            resource.to_string(),
            spec.primary_key()
                .iter()
                .map(|c| (raw_key(&normalizer, &records, c), root_key_column(c)))
                .collect(),
        );
    }
    let tables = normalizer.normalize_with_propagation(resource, &records, load_id, &propagation);
    let mut schema = schema.unwrap_or_else(|| Schema::new(resource));
    let root = root_hints(spec)?;
    let child = child_hints(spec);
    let mut names: Vec<&String> = tables.tables.keys().collect();
    names.sort();
    for name in names {
        let rows = &tables.tables[name];
        let hints = if name == resource {
            Some(&root)
        } else {
            child.as_ref()
        };
        update_schema(&mut schema, name, rows, hints);
        if name != resource
            && let Some(t) = schema.tables.get_mut(name.as_str())
            && t.root_table.as_deref() != Some(resource)
        {
            t.root_table = Some(resource.to_string());
        }
    }
    schema.update_hash();
    Ok(Normalized { tables, schema })
}

/// The source's own name for landed column `column`: the first record key
/// that normalizes to it (`issueId` for `issue_id`), else `column`. The
/// normalizer reads a propagated key from the raw record, and a manifest names
/// the column as it lands.
fn raw_key(normalizer: &RelationalNormalizer, records: &[Record], column: &str) -> String {
    records
        .iter()
        .flat_map(|r| r.keys())
        .find(|k| normalizer.naming.normalize(k) == column)
        .cloned()
        .unwrap_or_else(|| column.to_string())
}

#[cfg(test)]
#[path = "normalize_tests.rs"]
mod tests;
