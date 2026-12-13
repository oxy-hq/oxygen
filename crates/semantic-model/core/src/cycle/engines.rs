//! One planning engine per dialect for the whole cycle, built before anything
//! is spawned.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_core::connector::ConnectorProvider;

use super::scan::StaleWork;
use crate::rebuild::{build_layer_engine, connector_to_airlayer_dialect};

type Engine = Arc<oxy_airlayer_compat::SemanticEngine>;

/// The engine each stale rollup's database plans against, and the databases
/// that could not be reached.
///
/// `SemanticEngine::from_semantic_layer` validates the layer, so building it
/// per rollup meant a single malformed view failed every rollup in the
/// workspace — well-formed ones that built yesterday included — and said so
/// once per rollup. It also deep-copied every view into each task of an
/// unbounded fan-out. A layer that will not validate is one failure, once.
pub(super) struct Engines {
    /// Keyed by dialect, then indexed by database: two databases on the same
    /// dialect share one engine, and a cycle spanning dialects still gets the
    /// right one per rollup.
    by_dialect: Vec<(oxy_airlayer_compat::Dialect, Engine)>,
    by_database: HashMap<String, Engine>,
    /// Per DATABASE, not per cycle. `is_database_configured` already filtered
    /// the not-declared case, so what fails here is "configured but
    /// currently unreachable" — transient, and no reason for one warehouse's
    /// expired credential to take down every rollup on another. The rollups
    /// behind a failed database are reported individually, exactly as they
    /// would have been had `rebuild_rollup` resolved the connector itself.
    database_errors: HashMap<String, String>,
}

impl Engines {
    /// Resolve every stale rollup's database. `Err` is the cycle's failure
    /// message: the layer does not validate.
    pub(super) async fn build(
        ctx: &dyn ConnectorProvider,
        layer_views: &[oxy_airlayer_compat::View],
        stale_work: &[StaleWork],
    ) -> Result<Self, String> {
        let mut engines = Self {
            by_dialect: Vec::new(),
            by_database: HashMap::new(),
            database_errors: HashMap::new(),
        };
        for work in stale_work {
            if engines.knows(&work.database_name) {
                continue;
            }
            let Some(dialect) = engines.connect(ctx, &work.database_name).await else {
                continue;
            };
            let engine = engines.for_dialect(dialect, layer_views)?;
            engines
                .by_database
                .insert(work.database_name.clone(), engine);
        }
        Ok(engines)
    }

    pub(super) fn engine(&self, database_name: &str) -> Option<&Engine> {
        self.by_database.get(database_name)
    }

    pub(super) fn database_error(&self, database_name: &str) -> Option<&String> {
        self.database_errors.get(database_name)
    }

    fn knows(&self, database_name: &str) -> bool {
        self.by_database.contains_key(database_name)
            || self.database_errors.contains_key(database_name)
    }

    /// The database's dialect, or `None` after recording why it is unreachable.
    async fn connect(
        &mut self,
        ctx: &dyn ConnectorProvider,
        database_name: &str,
    ) -> Option<oxy_airlayer_compat::Dialect> {
        match ctx.get_connector(database_name).await {
            Ok(connector) => Some(connector_to_airlayer_dialect(connector.dialect())),
            Err(e) => {
                tracing::warn!(
                    database = %database_name,
                    error = %e,
                    "preagg: database unreachable; failing its rollups and continuing"
                );
                self.database_errors.insert(
                    database_name.to_string(),
                    format!("get_connector({database_name}) failed: {e}"),
                );
                None
            }
        }
    }

    fn for_dialect(
        &mut self,
        dialect: oxy_airlayer_compat::Dialect,
        layer_views: &[oxy_airlayer_compat::View],
    ) -> Result<Engine, String> {
        if let Some((_, engine)) = self.by_dialect.iter().find(|(d, _)| *d == dialect) {
            return Ok(Arc::clone(engine));
        }
        // A layer that will not validate is one failure, once — the whole
        // point of hoisting this out of the per-rollup path.
        let engine = build_layer_engine(layer_views.to_vec(), &dialect).map_err(|e| {
            format!(
                "preagg: the semantic model does not validate, so no rollup can be \
                 planned ({dialect:?}): {e}"
            )
        })?;
        self.by_dialect.push((dialect, Arc::clone(&engine)));
        Ok(engine)
    }
}
