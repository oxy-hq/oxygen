//! L1's warehouse decision log (module doc of [`super`], "Decisions"): one read at the grain
//! of the stage whose `action` lists `decisions.taken`, as [`DecisionRows`] per target series.

use super::{read, row_finding, targets_of, text};
use crate::batch::{FeatureId, SeriesKey, TargetId};
use crate::ports::PortError;
use crate::ports::Ports;
use crate::ports::semantic::{Column, StageRows};
use crate::rows::{DecisionRows, FindingBatch};
use crate::run_error::RunError;
use oxy_airdynamic_wire::codes::CheckCode;
use oxy_airdynamic_wire::world::{DecisionsDef, StageDef, WorldDef};
use std::collections::BTreeSet;
use std::sync::Arc;

use super::L1Call;

/// The stage whose `action` lists the decisions' `taken` measure.
fn decision_stage<'d>(def: &'d WorldDef, d: &DecisionsDef) -> Result<&'d StageDef, RunError> {
    def.stages
        .iter()
        .find(|s| s.action.contains(&d.taken))
        .ok_or_else(|| {
            RunError::Port(PortError::Refused(format!(
                "decisions.taken `{}` is no stage's action in world `{}`",
                d.taken, def.name
            )))
        })
}

/// The warehouse decision rows, one per (fetched row, target of the stage), and an
/// `InvalidRow` finding for each row whose `taken`, `recommended` or `propensity` is not
/// finite. A row with no `taken` is no decision.
pub(super) async fn fetch_decisions(
    p: &Ports,
    c: &L1Call<'_>,
    d: &DecisionsDef,
) -> Result<(DecisionRows, FindingBatch), RunError> {
    let def = &c.world.def;
    let stage = decision_stage(def, d)?;
    let mut measures: BTreeSet<String> = [&d.recommended, &d.taken].into_iter().cloned().collect();
    measures.extend(
        [&d.propensity, &d.arm, &d.policy_version]
            .into_iter()
            .flatten()
            .cloned(),
    );
    let rows = read(p, c, stage, measures).await?;
    let mut out = (DecisionRows::default(), FindingBatch::default());
    let cols = DecisionCols::of(&rows, d);
    for t in targets_of(def, stage) {
        let target = TargetId::from(t.name.as_str());
        for i in 0..rows.t.len() {
            let series = SeriesKey::new(&def.name, &t.name, &rows.entity[i]);
            match cols.row(i) {
                Decided::No => {}
                Decided::Invalid => out.1.push(row_finding(
                    CheckCode::InvalidRow,
                    &target,
                    &series,
                    rows.t[i],
                )),
                Decided::Yes(v) => push_decision(&mut out.0, (series, rows.t[i]), d, v),
            }
        }
    }
    Ok(out)
}

/// The decision log's columns in one read.
struct DecisionCols<'r> {
    recommended: Option<&'r Column>,
    taken: Option<&'r Column>,
    propensity: Option<&'r Column>,
    arm: Option<&'r Column>,
    policy_version: Option<&'r Column>,
}

/// One row's decision values: (recommended, taken, propensity, arm, policy version).
type DecisionValues = (Option<f64>, f64, Option<f64>, Option<Arc<str>>, Arc<str>);

enum Decided {
    No,
    Invalid,
    Yes(DecisionValues),
}

/// The raw value at `i`, keeping a non-finite one (so it can be refused).
fn raw(c: Option<&Column>, i: usize) -> Option<f64> {
    match c? {
        Column::F64(v) => v.get(i).copied().flatten(),
        Column::I64(v) => v.get(i).copied().flatten().map(|x| x as f64),
        Column::Str(_) => None,
    }
}

impl<'r> DecisionCols<'r> {
    fn of(rows: &'r StageRows, d: &DecisionsDef) -> Self {
        let col = |name: Option<&String>| name.and_then(|n| rows.columns.get(n));
        Self {
            recommended: col(Some(&d.recommended)),
            taken: col(Some(&d.taken)),
            propensity: col(d.propensity.as_ref()),
            arm: col(d.arm.as_ref()),
            policy_version: col(d.policy_version.as_ref()),
        }
    }

    fn row(&self, i: usize) -> Decided {
        let Some(taken) = raw(self.taken, i) else {
            return Decided::No;
        };
        let (recommended, propensity) = (raw(self.recommended, i), raw(self.propensity, i));
        let finite = [Some(taken), recommended, propensity]
            .into_iter()
            .flatten()
            .all(f64::is_finite);
        if !finite {
            return Decided::Invalid;
        }
        let arm = self.arm.and_then(|c| text(c, i));
        let policy = self
            .policy_version
            .and_then(|c| text(c, i))
            .unwrap_or_else(|| Arc::from(""));
        Decided::Yes((recommended, taken, propensity, arm, policy))
    }
}

fn push_decision(
    out: &mut DecisionRows,
    at: (SeriesKey, i64),
    d: &DecisionsDef,
    v: DecisionValues,
) {
    out.series.push(at.0);
    out.t.push(at.1);
    out.action.push(FeatureId::from(d.taken.as_str()));
    out.recommended.push(v.0);
    out.taken.push(v.1);
    out.propensity.push(v.2);
    out.arm.push(v.3);
    out.policy_version.push(v.4);
}
