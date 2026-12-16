//! A Rust synthetic world standing in for the TypeScript module of the `toy` fixture.

use oxy_airdynamic::batch::{EventBatch, TargetId};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::{Column, StageRows};
use oxy_airdynamic::rows::ProducerRows;
use oxy_airdynamic_wire::codes::CensorKind;
use oxy_airdynamic_wire::world::{ProducerDef, WorldDef};
use std::collections::BTreeMap;
use std::sync::Arc;

/// `observe` reads each of the stage's targets from its `actual` column: exact, except
/// `t > settled_through` → `unsettled [y, ∞)`, else `open == 0` → `closed` (unbounded), else
/// `on_hand == 0` → `right [y, ∞)`; a null `y` is `missing`, or left out past
/// `settled_through`. `on_hand` and `open` are matched by their last dotted segment, in `rows`
/// or else in `aux` at the same (entity, t).
/// `derive` is the identity and `events` is empty. `ingest` maps the producer's declared
/// `rows` columns to levels by suffix (`p10` → 0.1, `p50` → 0.5, `p90` → 0.9).
#[derive(Debug, Default)]
pub(crate) struct FakeModule;

fn value(c: &Column, i: usize) -> Option<f64> {
    match c {
        Column::F64(v) => v[i],
        Column::I64(v) => v[i].map(|x| x as f64),
        Column::Str(_) => None,
    }
}

fn by_suffix<'a>(rows: &'a StageRows, name: &str) -> Option<&'a Column> {
    let named = |k: &String| k.rsplit('.').next() == Some(name);
    rows.columns.iter().find(|(k, _)| named(k)).map(|(_, c)| c)
}

/// `name` at row `i` of `rows`, else at the same (entity, t) in `aux`.
fn flag(rows: &StageRows, aux: Option<&StageRows>, name: &str, i: usize) -> Option<f64> {
    if let Some(c) = by_suffix(rows, name) {
        return value(c, i);
    }
    let aux = aux?;
    let j = (0..aux.t.len()).find(|&j| aux.entity[j] == rows.entity[i] && aux.t[j] == rows.t[i])?;
    value(by_suffix(aux, name)?, j)
}

struct Facts {
    y: Option<f64>,
    unsettled: bool,
    open: Option<f64>,
    on_hand: Option<f64>,
}

/// `unsettled` first, then a closure (with or without a value: a closure is never `missing`,
/// §8.3), then a null value, then a stockout.
fn interval(f: &Facts) -> (f64, f64, CensorKind) {
    const INF: f64 = f64::INFINITY;
    match f.y {
        Some(y) if f.unsettled => (y, INF, CensorKind::Unsettled),
        _ if f.open == Some(0.0) => (-INF, INF, CensorKind::Closed),
        None => (-INF, INF, CensorKind::Missing),
        Some(y) if f.on_hand == Some(0.0) => (y, INF, CensorKind::Right),
        Some(y) => (y, y, CensorKind::Exact),
    }
}

fn observe_rows(c: &ModuleCall<'_>, rows: &StageRows, aux: Option<&StageRows>) -> ObservedRows {
    let stage = &*c.cx.stage;
    let mut out = ObservedRows::default();
    for target in c.def.targets.iter().filter(|t| t.stage == stage) {
        let actual = rows.columns.get(&target.actual);
        for i in 0..rows.t.len() {
            let facts = Facts {
                y: actual.and_then(|col| value(col, i)),
                unsettled: rows.t[i] > c.cx.settled_through,
                open: flag(rows, aux, "open", i),
                on_hand: flag(rows, aux, "on_hand", i),
            };
            if facts.y.is_none() && facts.unsettled {
                continue; // §8.1: an unsettled row with no value yet is left out
            }
            let (lo, hi, kind) = interval(&facts);
            out.entity.push(rows.entity[i].clone());
            out.target.push(TargetId::from(target.name.as_str()));
            out.t.push(rows.t[i]);
            out.lo.push(lo);
            out.hi.push(hi);
            out.kind.push(kind);
        }
    }
    out
}

fn refused(why: &str) -> PortError {
    PortError::Refused(why.to_string())
}

/// `pNN` → `NN / 100`.
fn level_of(column: &str) -> Option<f64> {
    let pct: u32 = column.rsplit('.').next()?.strip_prefix('p')?.parse().ok()?;
    (1..100).contains(&pct).then(|| f64::from(pct) / 100.0)
}

fn target_of(def: &WorldDef, p: &ProducerDef) -> Option<TargetId> {
    let name = p
        .target
        .clone()
        .or_else(|| p.targets.as_ref().and_then(|t| t.first().cloned()))
        .or_else(|| def.targets.first().map(|t| t.name.clone()))?;
    Some(TargetId::from(name.as_str()))
}

fn str_at(rows: &StageRows, name: Option<&String>, i: usize) -> Arc<str> {
    match name.and_then(|n| rows.columns.get(n)) {
        Some(Column::Str(v)) => v[i].clone().unwrap_or_else(|| Arc::from("")),
        _ => Arc::from(""),
    }
}

fn empty_rows(producer: &str, levels: Vec<f64>) -> ProducerRows {
    ProducerRows {
        producer: Arc::from(producer),
        target: vec![],
        entity: vec![],
        t: vec![],
        issued_at: vec![],
        model_version: vec![],
        config_hash: vec![],
        levels,
        q: vec![],
        point: vec![],
        prob: vec![],
        epistemic_sd: vec![],
        features: BTreeMap::new(),
        feature_available_at: BTreeMap::new(),
    }
}

/// The declared `rows` columns as (level, column), ascending by level.
fn level_grid<'a>(
    p: &ProducerDef,
    rows: &'a StageRows,
) -> Result<Vec<(f64, &'a Column)>, PortError> {
    let declared = p
        .rows
        .as_ref()
        .ok_or_else(|| refused("producer declares no rows"))?;
    let mut grid = declared
        .iter()
        .map(|col| Some((level_of(col)?, rows.columns.get(col)?)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| refused("a rows column has no pNN suffix or no data"))?;
    grid.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(grid)
}

/// One input row of a producer: where it came from and its quantiles.
struct InRow {
    i: usize,
    issued_at: i64,
    q: Vec<f64>,
}

fn push_row(
    out: &mut ProducerRows,
    rows: &StageRows,
    (target, mv): (&TargetId, Arc<str>),
    r: InRow,
) {
    out.target.push(target.clone());
    out.entity.push(rows.entity[r.i].clone());
    out.t.push(rows.t[r.i]);
    out.issued_at.push(r.issued_at);
    out.model_version.push(mv);
    out.config_hash.push(Arc::from(""));
    out.q.extend(r.q);
    out.point.push(None);
    out.prob.push(None);
    out.epistemic_sd.push(None);
}

fn ingest_rows(
    c: &ModuleCall<'_>,
    producer: &str,
    rows: &StageRows,
) -> Result<ProducerRows, PortError> {
    let p = c.def.producers.iter().find(|p| p.name == producer);
    let p = p.ok_or_else(|| refused("unknown producer"))?;
    let grid = level_grid(p, rows)?;
    let Some(Column::I64(issued)) = p.issued_at.as_ref().and_then(|n| rows.columns.get(n)) else {
        return Err(refused("no issued_at column"));
    };
    let target = target_of(c.def, p).ok_or_else(|| refused("no target"))?;
    let mut out = empty_rows(producer, grid.iter().map(|(l, _)| *l).collect());
    for i in 0..rows.t.len() {
        let q: Option<Vec<f64>> = grid.iter().map(|(_, col)| value(col, i)).collect();
        if let (Some(q), Some(issued_at)) = (q, issued[i]) {
            let mv = str_at(rows, p.model_version.as_ref(), i);
            push_row(&mut out, rows, (&target, mv), InRow { i, issued_at, q });
        }
    }
    Ok(out)
}

#[async_trait::async_trait]
impl WorldModuleRunner for FakeModule {
    async fn derive(&self, _: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        Ok(rows)
    }

    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        Ok(observe_rows(c, rows, aux))
    }

    async fn events(&self, _: &ModuleCall<'_>, _: &StageRows) -> Result<EventBatch, PortError> {
        Ok(EventBatch::default())
    }

    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        ingest_rows(c, producer, rows)
    }
}
