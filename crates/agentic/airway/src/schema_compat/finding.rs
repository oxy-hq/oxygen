//! What the change check can find, and how bad each finding is.

use serde::{Deserialize, Serialize};

/// How a branch's `.airway.yml` change lands on the live tables once merged.
///
/// Ordered by severity, so a pipeline's verdict is the `max` of its findings'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Airway's own additive evolution absorbs it: new tables, new columns,
    /// config that changes no stored shape.
    Additive,
    /// Merges cleanly, but something is left behind or could not be checked.
    Warning,
    /// Airway's schema migration is additive only, so this change needs an
    /// explicit **Reset schema** after merge (and usually a backfill).
    NeedsReset,
}

/// One thing the check noticed about a pipeline.
///
/// `resource` names what the connector advertises (`ResourceInfo.name`), or —
/// on [`Finding::TableRenamed`] — the normalizer output name a
/// `table_name_mappings` entry is keyed by. `table` names a destination table.
///
/// Serialize only: `ConfigOnly.field` is a `&'static str` naming a spec field,
/// and the check's consumers read the result as JSON rather than back into
/// this type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "finding", rename_all = "snake_case")]
pub enum Finding {
    ResourceAdded {
        resource: String,
    },
    TableAdded {
        table: String,
    },
    /// A new column on an existing table. Airway adds it on the next load.
    ColumnAdded {
        table: String,
        column: String,
    },
    /// A spec field that changes no stored shape: `description`,
    /// `concurrency`, `streaming`, `channel_capacity`, `allow_concurrent_runs`,
    /// `source.config` (with the same `kind`), or a narrower `resources:` list.
    ConfigOnly {
        field: &'static str,
    },
    /// `name` changed: a new state key and an empty cursor, so `append` tables
    /// re-extract history into the old tables.
    PipelineRenamed {
        from: String,
        to: String,
    },
    /// `database` or `dataset_name` changed. `from`/`to` read `database.dataset`.
    DestinationMoved {
        from: String,
        to: String,
    },
    SchemaSeparatorChanged {
        from: Option<String>,
        to: Option<String>,
    },
    SourceKindChanged {
        from: String,
        to: String,
    },
    WriteDispositionChanged {
        resource: String,
        from: String,
        to: String,
    },
    /// The key a `merge` or `replacing` table collapses on changed.
    PrimaryKeyChanged {
        resource: String,
        from: Option<Vec<String>>,
        to: Option<Vec<String>>,
    },
    TableRenamed {
        resource: String,
        from: String,
        to: String,
    },
    /// Airway would otherwise open a `<column>__v_<type>` variant column.
    ColumnTypeChanged {
        table: String,
        column: String,
        live: String,
        candidate: String,
    },
    /// A column the live table has that the candidate schema no longer
    /// produces. Airway keeps the column; it stops receiving values.
    ColumnRemoved {
        table: String,
        column: String,
    },
    ResourceRemoved {
        resource: String,
    },
    PipelineRemoved {
        name: String,
    },
    /// The stored schema lists a table Airhouse does not have.
    LiveDrift {
        table: String,
    },
    Unevaluated {
        reason: String,
    },
}

impl Finding {
    pub fn verdict(&self) -> Verdict {
        match self {
            Finding::ResourceAdded { .. }
            | Finding::TableAdded { .. }
            | Finding::ColumnAdded { .. }
            | Finding::ConfigOnly { .. } => Verdict::Additive,
            Finding::PipelineRenamed { .. }
            | Finding::DestinationMoved { .. }
            | Finding::SchemaSeparatorChanged { .. }
            | Finding::SourceKindChanged { .. }
            | Finding::WriteDispositionChanged { .. }
            | Finding::PrimaryKeyChanged { .. }
            | Finding::TableRenamed { .. }
            | Finding::ColumnTypeChanged { .. } => Verdict::NeedsReset,
            Finding::ColumnRemoved { .. }
            | Finding::ResourceRemoved { .. }
            | Finding::PipelineRemoved { .. }
            | Finding::LiveDrift { .. }
            | Finding::Unevaluated { .. } => Verdict::Warning,
        }
    }

    /// The finding's name, e.g. `WriteDispositionChanged`: its variant, read
    /// back from the serialized tag so a new variant needs no second list.
    pub fn kind(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or_default();
        let tag = value["finding"].as_str().unwrap_or_default();
        tag.split('_')
            .map(|word| {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            })
            .collect()
    }

    /// One line naming what changed, e.g. `orders: append → merge`, as the
    /// Previews tab shows it. Exhaustive on purpose: a new finding must say
    /// how it reads before it can ship. (Out of `oxy-api-previews`' report.)
    pub fn detail(&self) -> String {
        match self {
            Finding::ResourceAdded { resource } | Finding::ResourceRemoved { resource } => {
                resource.clone()
            }
            Finding::TableAdded { table } | Finding::LiveDrift { table } => table.clone(),
            Finding::ColumnAdded { table, column } | Finding::ColumnRemoved { table, column } => {
                format!("{table}.{column}")
            }
            Finding::ConfigOnly { field } => (*field).to_string(),
            Finding::PipelineRenamed { from, to }
            | Finding::DestinationMoved { from, to }
            | Finding::SourceKindChanged { from, to } => arrow(from, to),
            Finding::SchemaSeparatorChanged { from, to } => {
                arrow(&or_none(from.as_deref()), &or_none(to.as_deref()))
            }
            Finding::WriteDispositionChanged { resource, from, to }
            | Finding::TableRenamed { resource, from, to } => {
                format!("{resource}: {}", arrow(from, to))
            }
            Finding::PrimaryKeyChanged { resource, from, to } => {
                format!("{resource}: {}", arrow(&key(from), &key(to)))
            }
            Finding::ColumnTypeChanged {
                table,
                column,
                live,
                candidate,
            } => format!("{table}.{column}: {}", arrow(live, candidate)),
            Finding::PipelineRemoved { name } => name.clone(),
            Finding::Unevaluated { reason } => reason.clone(),
        }
    }

    /// What production needs after merge, in the words the Previews tab shows.
    /// `None` for an additive finding: nothing to do.
    pub fn prod_action(&self) -> Option<&'static str> {
        Some(match self {
            Finding::ResourceAdded { .. }
            | Finding::TableAdded { .. }
            | Finding::ColumnAdded { .. }
            | Finding::ConfigOnly { .. } => return None,
            Finding::PipelineRenamed { .. } => "Reset schema, or keep the old name",
            Finding::DestinationMoved { .. } => {
                "Reset schema on the old dataset; the new one starts empty"
            }
            Finding::SchemaSeparatorChanged { .. }
            | Finding::SourceKindChanged { .. }
            | Finding::TableRenamed { .. }
            | Finding::ColumnTypeChanged { .. } => "Reset schema",
            Finding::WriteDispositionChanged { .. } | Finding::PrimaryKeyChanged { .. } => {
                "Reset schema, then backfill"
            }
            Finding::ColumnRemoved { .. } => {
                "The live column is left behind and stops receiving values"
            }
            Finding::ResourceRemoved { .. } | Finding::PipelineRemoved { .. } => {
                "The live table is left behind, not dropped"
            }
            Finding::LiveDrift { .. } => "Investigate before merging",
            Finding::Unevaluated { .. } => "Check this pipeline by hand before merging",
        })
    }
}

fn arrow(from: &str, to: &str) -> String {
    format!("{from} → {to}")
}

fn or_none(v: Option<&str>) -> String {
    v.map_or_else(|| "none".to_string(), |s| format!("\"{s}\""))
}

fn key(k: &Option<Vec<String>>) -> String {
    match k {
        Some(cols) if !cols.is_empty() => format!("({})", cols.join(", ")),
        _ => "none".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_reads_as_the_contract_shows_it() {
        let f = Finding::WriteDispositionChanged {
            resource: "orders".into(),
            from: "append".into(),
            to: "merge".into(),
        };
        assert_eq!(f.kind(), "WriteDispositionChanged");
        assert_eq!(f.verdict(), Verdict::NeedsReset);
        assert_eq!(f.detail(), "orders: append → merge");
        assert_eq!(f.prod_action(), Some("Reset schema, then backfill"));
    }

    #[test]
    fn an_additive_finding_names_no_prod_action() {
        let f = Finding::ResourceAdded {
            resource: "refunds".into(),
        };
        assert_eq!(f.verdict(), Verdict::Additive);
        assert_eq!(f.prod_action(), None);
        assert_eq!(f.detail(), "refunds");
    }

    #[test]
    fn a_changed_key_names_both_sides() {
        let f = Finding::PrimaryKeyChanged {
            resource: "schools".into(),
            from: None,
            to: Some(vec!["ncessch".into(), "year".into()]),
        };
        assert_eq!(f.detail(), "schools: none → (ncessch, year)");
    }

    /// The kind is the variant's name for every finding, multi-word ones too:
    /// the Previews tab and stored reports key on it.
    #[test]
    fn every_kind_is_its_variant_name() {
        let s = String::new;
        let cases = [
            (
                Finding::ConfigOnly {
                    field: "description",
                },
                "ConfigOnly",
            ),
            (
                Finding::SchemaSeparatorChanged {
                    from: None,
                    to: Some("__".into()),
                },
                "SchemaSeparatorChanged",
            ),
            (
                Finding::ColumnTypeChanged {
                    table: s(),
                    column: s(),
                    live: s(),
                    candidate: s(),
                },
                "ColumnTypeChanged",
            ),
            (Finding::LiveDrift { table: s() }, "LiveDrift"),
            (Finding::Unevaluated { reason: s() }, "Unevaluated"),
            (Finding::PipelineRemoved { name: s() }, "PipelineRemoved"),
        ];
        for (finding, kind) in cases {
            assert_eq!(finding.kind(), kind);
        }
        let separator = Finding::SchemaSeparatorChanged {
            from: None,
            to: Some("__".into()),
        };
        assert_eq!(separator.detail(), "none → \"__\"");
    }
}
