//! `measure:` metrics: the semantic model's measure, run over the run's own simulated rows,
//! so a decision metric and the measure backtests and live experiments read are one
//! definition.
//!
//! Before the run, [`MeasureRows::build`] compiles each measure with airlayer against a
//! table of simulated rows (`SemanticEngine::with_relations`, one table per view, with
//! `candidate` and `scenario` as dimensions). During the run, the engine hands every step's
//! rows to a sink it opens per batch ([`sink`]), which appends them to those tables in an
//! in-memory DuckDB; after the batch's last step the sink runs each compiled measure and
//! hands back its total per candidate and scenario. Any measure airlayer compiles works:
//! sums, averages, ratios of measures, string filters.

#[cfg(test)]
mod bench;
mod sink;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT;
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_airlayer_compat::engine::relations::{RelationOverride, RelationOverrides};
use oxy_airlayer_compat::schema::models::MeasureType;
use oxy_airlayer_compat::{DatasourceDialectMap, Dialect, SemanticEngine, SemanticLayer};
use oxy_decision::DecisionSpec;
use oxy_decision::frame::BatchShape;
use oxy_decision::rows::{RowSink, RowSinks};
use oxy_decision::spec::{MeasureMetric, MetricSpec, SpecError};

/// The dimensions every simulated table carries.
pub const CANDIDATE: &str = "candidate";
pub const SCENARIO: &str = "scenario";

/// Every `measure:` metric of a run, compiled against the simulated tables.
#[derive(Debug, Clone)]
pub struct MeasureRows {
    tables: Vec<Table>,
    metrics: Vec<Compiled>,
    /// The bytes each batch's DuckDB may hold before it spills to disk; `None`: DuckDB's
    /// default (a share of the machine's memory).
    memory_limit: Option<u64>,
}

/// One view's simulated rows: a column per raw column its measures read.
#[derive(Debug, Clone)]
struct Table {
    name: String,
    /// `(raw column, the simulated name that holds it)`, in table order.
    columns: Vec<(String, String)>,
}

/// One metric's query over the simulated tables.
#[derive(Debug, Clone)]
struct Compiled {
    metric: String,
    sql: String,
    params: Vec<String>,
    /// Result aliases of the candidate, the scenario and the measure.
    aliases: [String; 3],
    /// A cell with no rows reads 0 (a sum or a count of nothing), not undefined.
    empty_is_zero: bool,
}

impl MeasureRows {
    /// `None` when `spec` has no `measure:` metric; every metric that cannot be compiled
    /// is refused, each named.
    pub fn build(spec: &DecisionSpec, layer: &SemanticLayer) -> Result<Option<Self>, SpecError> {
        let metrics: Vec<(&String, &MeasureMetric)> = (spec.metrics.iter())
            .filter_map(|(n, m)| match m {
                MetricSpec::Measure(m) => Some((n, m)),
                _ => None,
            })
            .collect();
        if metrics.is_empty() {
            return Ok(None);
        }
        let fail = |problems: Vec<String>| SpecError { problems };
        let engine = duckdb_engine(layer).map_err(|e| fail(vec![e]))?;
        let tables = tables(&engine, &metrics).map_err(fail)?;
        let sim = simulated(&engine, &tables).map_err(|e| fail(vec![e]))?;
        let mut compiled = vec![];
        let mut problems = vec![];
        for (name, m) in metrics {
            match compile(layer, &sim, name, m) {
                Ok(c) => compiled.push(c),
                Err(why) => problems.push(format!("metrics.{name}: {why}")),
            }
        }
        match problems.is_empty() {
            true => Ok(Some(Self {
                tables: tables.into_values().collect(),
                metrics: compiled,
                memory_limit: None,
            })),
            false => Err(fail(problems)),
        }
    }
}

impl RowSinks for MeasureRows {
    fn open(&self, shape: BatchShape) -> Result<Box<dyn RowSink>, String> {
        sink::DuckDbSink::open(self, shape).map(|s| Box::new(s) as Box<dyn RowSink>)
    }
}

/// The workspace's model compiled for DuckDB, where the simulated rows live. Built once per
/// run, not taken from `SemanticEngineCache`: that cache is keyed by the workspace's own
/// dialects, and this engine only ever compiles against the run's in-memory tables.
fn duckdb_engine(layer: &SemanticLayer) -> Result<SemanticEngine, String> {
    SemanticEngine::from_semantic_layer(
        layer.clone(),
        DatasourceDialectMap::with_default(Dialect::DuckDB),
    )
    .map_err(|e| format!("the semantic model does not build: {e}"))
}

fn table_name(view: &str) -> String {
    format!("sim_{view}")
}

/// Per view, the raw columns its measures read and where each comes from. A column read
/// on another view, or mapped two ways, is refused.
fn tables(
    engine: &SemanticEngine,
    metrics: &[(&String, &MeasureMetric)],
) -> Result<BTreeMap<String, Table>, Vec<String>> {
    let mut sources: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut problems = vec![];
    for (name, m) in metrics {
        let at = |why: String| format!("metrics.{name}: {why}");
        let (view, cols) = match read(engine, m) {
            Ok(r) => r,
            Err(why) => {
                problems.push(at(why));
                continue;
            }
        };
        let table = sources.entry(view).or_default();
        for col in cols {
            let src = m.columns.get(&col).cloned().unwrap_or_else(|| col.clone());
            match table.get(&col) {
                Some(prev) if *prev != src => problems.push(at(format!(
                    "maps column `{col}` to `{src}`, another metric maps it to `{prev}`"
                ))),
                _ => {
                    table.insert(col, src);
                }
            }
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok((sources.into_iter())
        .map(|(view, cols)| {
            let table = Table {
                name: table_name(&view),
                columns: cols.into_iter().collect(),
            };
            (view, table)
        })
        .collect())
}

/// The measure's view and the raw columns it reads, all on that view (only its rows are
/// simulated); a `columns:` key it does not read is refused.
fn read(engine: &SemanticEngine, m: &MeasureMetric) -> Result<(String, BTreeSet<String>), String> {
    let view = (m.measure.split_once('.').map(|(v, _)| v))
        .ok_or_else(|| format!("`{}` is not a view.measure name", m.measure))?;
    let request = QueryRequest {
        measures: vec![m.measure.clone()],
        ..QueryRequest::new()
    };
    let mut read = engine.columns_read(&request).map_err(|e| e.to_string())?;
    if let Some(other) = read.keys().find(|v| *v != view) {
        return Err(format!(
            "measure `{}` reads view `{other}`; only `{view}`'s rows are simulated",
            m.measure
        ));
    }
    let cols = read.remove(view).unwrap_or_default();
    if let Some(extra) = m.columns.keys().find(|c| !cols.contains(*c)) {
        return Err(format!(
            "`columns` maps `{extra}`, which measure `{}` does not read",
            m.measure
        ));
    }
    Ok((view.to_string(), cols))
}

/// The engine whose measures' views read the simulated tables.
fn simulated(
    engine: &SemanticEngine,
    tables: &BTreeMap<String, Table>,
) -> Result<SemanticEngine, String> {
    let views = (tables.iter())
        .map(|(view, t)| {
            let o = RelationOverride {
                table: t.name.clone(),
                dimensions: vec![CANDIDATE.into(), SCENARIO.into()],
            };
            (view.clone(), o)
        })
        .collect();
    let overrides = RelationOverrides {
        dialect: Dialect::DuckDB,
        views,
    };
    engine.with_relations(&overrides).map_err(|e| e.to_string())
}

/// `m`'s measure by candidate and scenario over the simulated tables.
fn compile(
    layer: &SemanticLayer,
    sim: &SemanticEngine,
    metric: &str,
    m: &MeasureMetric,
) -> Result<Compiled, String> {
    let view = m
        .measure
        .split_once('.')
        .map(|(v, _)| v)
        .unwrap_or_default();
    let dims = [CANDIDATE, SCENARIO].map(|d| format!("{view}.{d}"));
    let request = QueryRequest {
        measures: vec![m.measure.clone()],
        dimensions: dims.to_vec(),
        limit: Some(UNBOUNDED_QUERY_LIMIT),
        ..QueryRequest::new()
    };
    let q = (sim.compile_query(&request)).map_err(|e| format!("measure `{}`: {e}", m.measure))?;
    let alias = |member: &str| {
        (q.columns.iter())
            .find(|c| c.member == member)
            .map(|c| c.alias.clone())
            .ok_or_else(|| format!("the compiled query has no `{member}` column"))
    };
    let aliases = [alias(&dims[0])?, alias(&dims[1])?, alias(&m.measure)?];
    Ok(Compiled {
        metric: metric.to_string(),
        sql: q.sql,
        params: q.params,
        aliases,
        empty_is_zero: additive(layer, &m.measure),
    })
}

/// Whether the measure is a sum or a count, whose total over no rows is 0.
fn additive(layer: &SemanticLayer, measure: &str) -> bool {
    let Some((view, name)) = measure.split_once('.') else {
        return false;
    };
    (layer.views.iter())
        .filter(|v| v.name == view)
        .flat_map(|v| v.measures.iter().flatten())
        .find(|m| m.name == name)
        .is_some_and(|m| matches!(m.measure_type, MeasureType::Sum | MeasureType::Count))
}

impl MeasureRows {
    /// Columns the sink writes per row-step, over every simulated table (with the
    /// candidate and scenario keys): what a batch's rows cost it.
    pub fn columns_per_row_step(&self) -> usize {
        (self.tables.iter()).map(|t| t.columns.len() + 2).sum()
    }

    /// Spill each batch's DuckDB to disk past `bytes`.
    pub fn with_memory_limit(mut self, bytes: Option<u64>) -> Self {
        self.memory_limit = bytes;
        self
    }
}
