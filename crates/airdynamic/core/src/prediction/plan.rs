//! The pure plan: ids, horizon, row checks, first-seen and leakage, then the batches.

use super::{RecordInput, RecordPlan, check_declared, identity, producer_def, refused};
use crate::batch::{ModelRef, PredictionBatch, SeriesKey, TargetId};
use crate::checks::{AsOf, is_backfill};
use crate::dist::{Dists, Support};
use crate::error::{IssueCode, KernelError, RowIssue, row_u32};
use crate::grain::{Grain, grain_of, step_start_utc_us, to_step};
use crate::ports::control::ModelIdentity;
use crate::rows::{Finding, ProducerRows};
use crate::run_error::RunError;
use crate::validate::validate;
use oxy_airdynamic_wire::codes::CheckCode;
use oxy_airdynamic_wire::ids::{PredictionKey, prediction_id};
use oxy_airdynamic_wire::world::{ProducerDef, StageDef, Step, TargetDef, WorldDef};
use std::collections::BTreeMap;

/// A target, its stage and the stage's grain.
pub(super) struct TargetCtx<'d> {
    pub(super) def: &'d TargetDef,
    pub(super) stage: &'d StageDef,
    pub(super) grain: Grain,
}

/// What the writer computes per row before any check.
pub(super) struct Keyed {
    pub(super) series: SeriesKey,
    pub(super) id: [u8; 16],
    pub(super) issue_step: i64,
    pub(super) horizon: i64,
}

pub(super) struct Writer<'a> {
    pub(super) i: &'a RecordInput<'a>,
    pub(super) producer: &'a ProducerDef,
    pub(super) targets: BTreeMap<&'a str, TargetCtx<'a>>,
    pub(super) keys: Vec<Keyed>,
    pub(super) state: super::leak::StateIndex<'a>,
    pub(super) out: RecordPlan,
}

/// The shape check, `check_declared`, and a writer with every row keyed.
fn writer<'a>(i: &'a RecordInput<'a>) -> Result<Writer<'a>, RunError> {
    i.rows.check_shape()?;
    let world = &i.def.def;
    check_declared(world, i.rows)?;
    let mut w = Writer {
        i,
        producer: producer_def(world, &i.rows.producer)?,
        targets: target_ctx(world)?,
        keys: vec![],
        state: super::leak::index_state(i.ctx.state),
        out: RecordPlan::default(),
    };
    w.keys = (0..i.rows.len()).map(|r| w.key(r)).collect();
    Ok(w)
}

pub(super) fn plan(i: &RecordInput) -> Result<RecordPlan, RunError> {
    let mut w = writer(i)?;
    let live = w.duplicates()?;
    let live = w.valid(live)?;
    let live = w.first_seen(live);
    let live = w.no_leak(live)?;
    let violations = w.support(&live)?;
    w.assemble(&live, &violations)?;
    w.out.rejected.sort_by_key(|issue| issue.row);
    Ok(w.out)
}

/// The identities of the rows that pass `check_declared` and the row-local checks
/// (duplicates, quantiles, scalars, horizon, leak), sorted and deduped.
pub(super) fn checked(i: &RecordInput) -> Result<Vec<ModelIdentity>, RunError> {
    let mut w = writer(i)?;
    let live = w.duplicates()?;
    let live = w.valid(live)?;
    let live = w.no_leak(live)?;
    let rows = w.rows();
    let world = &i.def.def.name;
    let mut ids: Vec<ModelIdentity> = live
        .iter()
        .map(|&r| {
            identity(
                world,
                &rows.producer,
                &rows.model_version[r],
                &rows.config_hash[r],
            )
        })
        .collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// Per incoming row, its series and prediction id (what the I/O half reads history by).
pub(super) fn keys(i: &RecordInput) -> Result<Vec<(SeriesKey, [u8; 16])>, RunError> {
    let w = writer(i)?;
    Ok(w.keys.into_iter().map(|k| (k.series, k.id)).collect())
}

fn target_ctx(def: &WorldDef) -> Result<BTreeMap<&str, TargetCtx<'_>>, RunError> {
    let mut out = BTreeMap::new();
    for t in &def.targets {
        let stage = def
            .stages
            .iter()
            .find(|s| s.name == t.stage)
            .ok_or_else(|| refused(format!("target `{}` names no stage", t.name)))?;
        let grain = grain_of(&stage.grain)?;
        out.insert(
            t.name.as_str(),
            TargetCtx {
                def: t,
                stage,
                grain,
            },
        );
    }
    Ok(out)
}

/// The nominal length of one step: the grace of the as-of rule.
fn step_us(step: Step) -> i64 {
    const HOUR_US: i64 = 3_600_000_000;
    match step {
        Step::Hour => HOUR_US,
        Step::Day => 24 * HOUR_US,
        Step::Week => 7 * 24 * HOUR_US,
    }
}

fn bits(x: &[f64]) -> impl Iterator<Item = u64> + '_ {
    x.iter().map(|v| v.to_bits())
}

fn opt_bits(x: Option<f64>) -> Option<u64> {
    x.map(f64::to_bits)
}

fn non_finite(x: Option<f64>) -> bool {
    x.is_some_and(|v| !v.is_finite())
}

impl<'a> Writer<'a> {
    pub(super) fn rows(&self) -> &'a ProducerRows {
        self.i.rows
    }

    pub(super) fn target(&self, r: usize) -> &TargetCtx<'a> {
        // `check_declared` has shown every row's target is declared.
        &self.targets[&*self.rows().target[r].0]
    }

    fn key(&self, r: usize) -> Keyed {
        let (rows, world) = (self.rows(), self.i.def.def.name.as_str());
        let target = &*rows.target[r].0;
        let series = SeriesKey::new(world, target, &rows.entity[r]);
        let issue_step = to_step(&self.target(r).grain, rows.issued_at[r]);
        let id = prediction_id(&PredictionKey {
            world,
            world_kind: self.i.world_kind,
            target,
            series_key: &series.0,
            producer: &rows.producer,
            model_version: &rows.model_version[r],
            config_hash: &rows.config_hash[r],
            issued_at_us: rows.issued_at[r],
            target_step: rows.t[r],
        });
        let horizon = rows.t[r].saturating_sub(issue_step);
        Keyed {
            series,
            id,
            issue_step,
            horizon,
        }
    }

    pub(super) fn finding(&mut self, check: CheckCode, r: usize, value: Option<f64>) {
        let rows = self.rows();
        self.out.findings.push(Finding {
            check,
            target: Some(rows.target[r].clone()),
            producer: Some(rows.producer.clone()),
            series: Some(self.keys[r].series.clone()),
            t: Some(rows.t[r]),
            count: 1,
            value,
        });
    }

    pub(super) fn reject(&mut self, r: usize, code: IssueCode) -> Result<(), RunError> {
        let check = match code {
            IssueCode::Leak => CheckCode::Leak,
            _ => CheckCode::InvalidRow,
        };
        self.finding(check, r, None);
        self.out.rejected.push(RowIssue {
            row: row_u32(r)?,
            code,
        });
        Ok(())
    }

    /// Rows `a` and `b` carry bit-equal quantiles, point, probability, epistemic sd and
    /// features, each available at the same time: the same row sent twice.
    fn same_values(&self, a: usize, b: usize) -> bool {
        let (rows, k) = (self.rows(), self.rows().levels.len());
        bits(&rows.q[a * k..(a + 1) * k]).eq(bits(&rows.q[b * k..(b + 1) * k]))
            && opt_bits(rows.point[a]) == opt_bits(rows.point[b])
            && opt_bits(rows.prob[a]) == opt_bits(rows.prob[b])
            && opt_bits(rows.epistemic_sd[a]) == opt_bits(rows.epistemic_sd[b])
            && rows.features.iter().all(|(f, c)| {
                c[a].to_bits() == c[b].to_bits()
                    && super::leak::own_available_at(rows, f, a)
                        == super::leak::own_available_at(rows, f, b)
            })
    }

    /// Duplicate ids within one call: bit-identical rows collapse to the first; when any row
    /// of an id differs, every row of that id is rejected as `DuplicateId`.
    fn duplicates(&mut self) -> Result<Vec<usize>, RunError> {
        let mut by_id: BTreeMap<[u8; 16], Vec<usize>> = BTreeMap::new();
        for (r, k) in self.keys.iter().enumerate() {
            by_id.entry(k.id).or_default().push(r);
        }
        let mut live = vec![];
        for rs in by_id.into_values() {
            if rs[1..].iter().all(|&b| self.same_values(rs[0], b)) {
                live.push(rs[0]);
            } else {
                for r in rs {
                    self.reject(r, IssueCode::DuplicateId)?;
                }
            }
        }
        live.sort_unstable();
        Ok(live)
    }

    /// Row-local checks: quantiles, scalars, features, horizon.
    fn valid(&mut self, live: Vec<usize>) -> Result<Vec<usize>, RunError> {
        let mut kept = vec![];
        for r in live {
            match self.row_issue(r)? {
                Some(code) => self.reject(r, code)?,
                None => kept.push(r),
            }
        }
        Ok(kept)
    }

    fn row_issue(&self, r: usize) -> Result<Option<IssueCode>, RunError> {
        if let Some(code) = self.dist_issue(r)? {
            return Ok(Some(code));
        }
        if let Some(code) = self.scalar_issue(r) {
            return Ok(Some(code));
        }
        Ok((self.keys[r].horizon < 0).then_some(IssueCode::NegativeHorizon))
    }

    fn dist_issue(&self, r: usize) -> Result<Option<IssueCode>, RunError> {
        let (rows, k) = (self.rows(), self.rows().levels.len());
        if k == 0 {
            return Ok(None);
        }
        let [lo, hi] = self.target(r).def.support;
        let d = Dists {
            levels: &rows.levels,
            values: &rows.q[r * k..(r + 1) * k],
            support: Support { lo, hi },
        };
        Ok(validate(&d, None)?.first().map(|i| i.code))
    }

    /// `validate` needs levels, so the scalars are checked here: no NaN or infinity anywhere,
    /// and a probability inside `[0, 1]`.
    fn scalar_issue(&self, r: usize) -> Option<IssueCode> {
        let rows = self.rows();
        let nan = [rows.point[r], rows.prob[r], rows.epistemic_sd[r]]
            .into_iter()
            .any(non_finite)
            || rows.features.values().any(|c| !c[r].is_finite());
        if nan {
            return Some(IssueCode::NanValue);
        }
        let outside = rows.prob[r].is_some_and(|p| !(0.0..=1.0).contains(&p));
        outside.then_some(IssueCode::QuantileOutsideSupport)
    }

    /// The newest version of each existing prediction, by id.
    fn existing(&self) -> BTreeMap<[u8; 16], (&'a PredictionBatch, usize)> {
        let mut idx: BTreeMap<[u8; 16], (&PredictionBatch, usize)> = BTreeMap::new();
        for b in self.i.ctx.existing {
            for j in 0..b.len() {
                let slot = idx.entry(b.id[j]).or_insert((b, j));
                if b.recorded_at[j] >= slot.0.recorded_at[slot.1] {
                    *slot = (b, j);
                }
            }
        }
        idx
    }

    /// Row `r` equals version `j` of `b`: bit-equal levels, quantiles, point and probability.
    fn equals_existing(&self, r: usize, b: &PredictionBatch, j: usize) -> bool {
        let (rows, k) = (self.rows(), b.levels.len());
        bits(&rows.levels).eq(bits(&b.levels))
            && bits(&rows.q[r * k..(r + 1) * k]).eq(bits(&b.q[j * k..(j + 1) * k]))
            && opt_bits(rows.point[r]) == opt_bits(b.point[j])
            && opt_bits(rows.prob[r]) == opt_bits(b.prob[j])
    }

    /// First-seen `recorded_at` (design §11.1, Call 52): an unchanged re-send is dropped and counted, whoever sends it.
    fn first_seen(&mut self, live: Vec<usize>) -> Vec<usize> {
        let existing = self.existing();
        let mut per_target: BTreeMap<TargetId, u64> = BTreeMap::new();
        let mut kept = vec![];
        for r in live {
            let same = existing
                .get(&self.keys[r].id)
                .is_some_and(|&(b, j)| self.equals_existing(r, b, j));
            if same {
                *per_target.entry(self.rows().target[r].clone()).or_default() += 1;
            } else {
                kept.push(r);
            }
        }
        for (target, count) in per_target {
            let n = u32::try_from(count).unwrap_or(u32::MAX);
            self.out.unchanged = self.out.unchanged.saturating_add(n);
            self.out.findings.push(Finding {
                check: CheckCode::Unchanged,
                target: Some(target),
                producer: Some(self.rows().producer.clone()),
                series: None,
                t: None,
                count,
                value: None,
            });
        }
        kept
    }
}

impl Writer<'_> {
    /// Builds the batches: one level grid per call (every row shares `levels`), rows sorted
    /// by id, plus the rows' own features as state at the issue step.
    fn assemble(&mut self, live: &[usize], violations: &[u16]) -> Result<(), RunError> {
        let mut order: Vec<(usize, u16)> = live
            .iter()
            .copied()
            .zip(violations.iter().copied())
            .collect();
        order.sort_by_key(|&(r, _)| self.keys[r].id);
        let mut b = PredictionBatch {
            levels: self.rows().levels.clone(),
            ..PredictionBatch::default()
        };
        for &(r, v) in &order {
            self.push_row(&mut b, r, v)?;
        }
        if !b.is_empty() {
            self.out.accepted.push(b);
        }
        self.own_state(live);
        Ok(())
    }

    /// Appends row `r`. An identity with no registry id is `InvalidRow`, never a nil id.
    fn push_row(&self, b: &mut PredictionBatch, r: usize, violation: u16) -> Result<(), RunError> {
        let (rows, key, now) = (self.rows(), &self.keys[r], self.i.ctx.now_us);
        let (k, grain) = (rows.levels.len(), self.target(r).grain);
        let as_of = AsOf {
            recorded_at_us: now,
            issued_at_us: rows.issued_at[r],
            target_start_utc_us: step_start_utc_us(&grain, rows.t[r]),
            grace_us: step_us(grain.step),
        };
        let who = identity(
            &self.i.def.def.name,
            &rows.producer,
            &rows.model_version[r],
            &rows.config_hash[r],
        );
        let model_id = self
            .i
            .ctx
            .model_ids
            .get(&who)
            .copied()
            .ok_or(KernelError::InvalidRow {
                row: r,
                reason: "no model id for the row's identity",
            })?;
        b.id.push(key.id);
        b.series.push(key.series.clone());
        b.target.push(rows.target[r].clone());
        b.t.push(rows.t[r]);
        b.issued_at.push(rows.issued_at[r]);
        b.recorded_at.push(now);
        b.horizon
            .push(u32::try_from(key.horizon).unwrap_or(u32::MAX));
        b.producer.push(ModelRef {
            model_id,
            family: rows.producer.clone(),
            version: rows.model_version[r].clone(),
            config_hash: rows.config_hash[r].clone(),
        });
        b.q.extend_from_slice(&rows.q[r * k..(r + 1) * k]);
        b.point.push(rows.point[r]);
        b.epistemic_sd.push(rows.epistemic_sd[r]);
        b.prob.push(rows.prob[r]);
        b.backfill.push(is_backfill(&as_of));
        b.support_violation.push(violation);
        Ok(())
    }

    /// The accepted rows' own features become state values at the issue step, available at
    /// their stamp (else `issued_at`), sorted by (series, t, feature, available_at), one row per
    /// (series, t, feature): the earliest available, so several horizons issued together write
    /// their shared feature once (the store keeps one row per key per run).
    fn own_state(&mut self, live: &[usize]) {
        let rows = self.rows();
        let mut vals = vec![];
        for &r in live {
            let k = &self.keys[r];
            for (f, col) in &rows.features {
                let at = super::leak::own_available_at(rows, f, r);
                vals.push((k.series.clone(), k.issue_step, f.clone(), at, col[r]));
            }
        }
        vals.sort_by(|a, b| (&a.0, a.1, &a.2, a.3).cmp(&(&b.0, b.1, &b.2, b.3)));
        vals.dedup_by(|b, a| (&a.0, a.1, &a.2) == (&b.0, b.1, &b.2));
        let s = &mut self.out.state;
        for (series, t, feature, at, value) in vals {
            s.series.push(series);
            s.t.push(t);
            s.feature.push(feature);
            s.value.push(value);
            s.available_at.push(at);
        }
    }
}
