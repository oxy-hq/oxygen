//! [`SemanticCatalog`]: the workspace's semantic model, as an agent run holds
//! it. The react tools read the engine inside it; this module adds loading,
//! the live rollup set, and the views whose data coverage a run is told.

use std::path::PathBuf;

use oxy_airlayer_compat::schema::models::View;

use crate::airlayer_compat;

/// The semantic model behind a run, backed by [`oxy_airlayer_compat::SemanticEngine`].
pub struct SemanticCatalog {
    engine: oxy_airlayer_compat::SemanticEngine,
    /// Memoized [`SemanticCatalog::live_rollups`]. The views behind it are
    /// fixed at construction, so the resolve is worth doing once.
    live_rollups: std::sync::OnceLock<oxy_airlayer_compat::preagg::LiveRollups>,
}

/// A view whose data coverage the freshness hint reports, from its `meta:`:
///
/// ```yaml
/// meta:
///   freshness_watermark_column: ["business_date"]
///   freshness_expected_cadence: ["several times daily"]
/// ```
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FreshnessTarget {
    pub view: String,
    /// Underlying database table, or the view's name when it has none.
    pub table: String,
    /// The view's `datasource:`. `None` means "use the default connector".
    pub datasource: Option<String>,
    /// SQL whose `MAX(..)` is the date the data runs through: the declared
    /// column's dimension `expr`, or the column itself when no dimension
    /// matches it.
    pub watermark_expr: String,
    pub expected_cadence: Option<String>,
}

impl std::fmt::Debug for SemanticCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SemanticCatalog")
            .field("views", &self.engine.views().len())
            .finish()
    }
}

impl SemanticCatalog {
    pub fn from_engine(engine: oxy_airlayer_compat::SemanticEngine) -> Self {
        Self {
            engine,
            live_rollups: std::sync::OnceLock::new(),
        }
    }

    /// Load from an explicit list of `.view.yml` and `.topic.yml` paths, each
    /// classified by its filename suffix.
    pub fn load_files(
        paths: &[PathBuf],
        dialects: oxy_airlayer_compat::DatasourceDialectMap,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        // Parsing goes through the canonical infra shim (re-exported as
        // `airlayer_compat::build_layer`) so analytics agrees with every
        // other semantic-file consumer. Dialect-aware engine construction
        // stays here — it is analytics-specific.
        let layer = airlayer_compat::build_layer(paths)?;
        let engine = oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, dialects)
            .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> {
                Box::new(std::io::Error::other(e.to_string()))
            })?;
        Ok(Self::from_engine(engine))
    }

    pub fn engine(&self) -> &oxy_airlayer_compat::SemanticEngine {
        &self.engine
    }

    /// The `(view_name, rollup_hash)` pairs this catalog's schema declares
    /// right now — airlayer's `live` set, which is what stops a rollup built
    /// from a since-edited definition answering a query.
    ///
    /// The coverage check that picks a rollup (`covers`) compares member
    /// *names* only, and never looks at the stored artifact. An edit that
    /// renames nothing — `expr: amount` to `expr: amount - refunds`,
    /// `type: sum` to `type: avg`, a new measure `filters:` entry, a repointed
    /// `table:` — moves the rollup's hash while leaving every name identical,
    /// so the old row keeps matching and the old numbers keep answering under
    /// the Pre-aggregated badge. Handing this set to `try_resolve_preagg` is
    /// what declines that row.
    pub fn live_rollups(&self) -> &oxy_airlayer_compat::preagg::LiveRollups {
        self.live_rollups.get_or_init(|| {
            let views: Vec<&View> = self.engine.views().iter().collect();
            oxy_airlayer_compat::live_rollups_or_decline(&views)
        })
    }

    /// The views that declare a `freshness_watermark_column`, one per table,
    /// sorted by view name. Two views over one table give the first of them,
    /// in the engine's order, when that one declares it.
    ///
    /// A `sql:` view is left out: it names no relation to read
    /// `MAX(watermark)` from, and running its whole SQL once per chat to find
    /// one date is not a cost a best-effort line may take.
    pub(crate) fn freshness_targets(&self) -> Vec<FreshnessTarget> {
        let mut tables: Vec<&str> = self.engine.views().iter().map(relation).collect();
        tables.sort_unstable();
        tables.dedup();
        let mut targets: Vec<FreshnessTarget> = tables
            .into_iter()
            .filter_map(|table| {
                let reads = |v: &&View| {
                    v.name.eq_ignore_ascii_case(table) || relation(v).eq_ignore_ascii_case(table)
                };
                self.engine.views().iter().find(reads)
            })
            .filter_map(freshness_target)
            .collect();
        targets.sort_by(|a, b| a.view.cmp(&b.view));
        targets.dedup_by(|a, b| a.view == b.view);
        targets
    }
}

/// The table a view reads, or its name when it declares none.
fn relation(view: &View) -> &str {
    view.table.as_deref().unwrap_or(&view.name)
}

fn freshness_target(view: &View) -> Option<FreshnessTarget> {
    if view.table.is_none() && view.sql.is_some() {
        return None;
    }
    let column = meta_first(view, "freshness_watermark_column")?;
    let declared = view
        .dimensions
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(&column) || d.expr.eq_ignore_ascii_case(&column));
    Some(FreshnessTarget {
        view: view.name.clone(),
        table: relation(view).to_string(),
        datasource: view.datasource.clone(),
        watermark_expr: declared.map_or(column, |d| d.expr.clone()),
        expected_cadence: meta_first(view, "freshness_expected_cadence"),
    })
}

/// The first value of the view's `meta: <key>`, trimmed; `None` when blank.
fn meta_first(view: &View, key: &str) -> Option<String> {
    let value = view.meta.as_ref()?.get(key)?.first()?.trim();
    (!value.is_empty()).then(|| value.to_string())
}

#[cfg(test)]
#[path = "semantic_tests.rs"]
mod tests;
