//! The built-in module of an `observe: exact` world (design §9.3): no TypeScript, so no build
//! to publish. `observe` reads each target's `actual` as exact.

use crate::batch::{EventBatch, TargetId};
use crate::ports::PortError;
use crate::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner};
use crate::ports::semantic::{Column, StageRows};
use crate::rows::ProducerRows;
use oxy_airdynamic_wire::codes::CensorKind;

/// Runs an `observe: exact` world. `derive` returns its input, `events` is empty and `ingest`
/// is refused (the world check refuses a warehouse producer, so no run calls it).
#[derive(Debug, Default, Clone, Copy)]
pub struct BuiltinModule;

fn value(c: &Column, i: usize) -> Option<f64> {
    match c {
        Column::F64(v) => v[i],
        Column::I64(v) => v[i].map(|x| x as f64),
        Column::Str(_) => None,
    }
}

/// A null actual is `missing` and unbounded; a row after `settled_through` is `unsettled` and
/// a row at or before it `exact`, each `[y, y]`.
fn interval(y: Option<f64>, t: i64, settled_through: i64) -> (f64, f64, CensorKind) {
    match y {
        None => (f64::NEG_INFINITY, f64::INFINITY, CensorKind::Missing),
        Some(y) if t > settled_through => (y, y, CensorKind::Unsettled),
        Some(y) => (y, y, CensorKind::Exact),
    }
}

fn observe_rows(c: &ModuleCall<'_>, rows: &StageRows) -> ObservedRows {
    let stage = &*c.cx.stage;
    let mut out = ObservedRows::default();
    for target in c.def.targets.iter().filter(|t| t.stage == stage) {
        let actual = rows.columns.get(&target.actual);
        for i in 0..rows.t.len() {
            let y = actual.and_then(|col| value(col, i));
            let (lo, hi, kind) = interval(y, rows.t[i], c.cx.settled_through);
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

#[async_trait::async_trait]
impl WorldModuleRunner for BuiltinModule {
    async fn derive(&self, _: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        Ok(rows)
    }

    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        _aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        Ok(observe_rows(c, rows))
    }

    async fn events(&self, _: &ModuleCall<'_>, _: &StageRows) -> Result<EventBatch, PortError> {
        Ok(EventBatch::default())
    }

    async fn ingest(
        &self,
        _: &ModuleCall<'_>,
        _: &str,
        _: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        Err(PortError::Refused(
            "an observe: exact world has no ingest".into(),
        ))
    }
}
