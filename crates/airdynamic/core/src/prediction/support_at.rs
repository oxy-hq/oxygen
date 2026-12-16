//! Support at record time (design §8.4, Call 54): marginal bins, then declared pairs; a
//! feature with no visible state is out of support (fail closed).

use super::plan::Writer;
use crate::batch::{FeatureId, TargetId};
use crate::error::KernelError;
use crate::ports::store::SupportBins;
use crate::rows::Finding;
use crate::run_error::RunError;
use crate::support::{PairSummary, combine_violations, support_check, support_pairs_check};
use oxy_airdynamic_wire::codes::CheckCode;
use std::collections::BTreeMap;

/// Per-row violation codes, and per row the first missing value's code.
type Coded = (Vec<u16>, Vec<Option<u16>>);

/// `a` unless `b` names an earlier violation (codes are 1-based; 0 is none).
fn first_code(a: u16, b: Option<u16>) -> u16 {
    match b {
        Some(b) if a == 0 || b < a => b,
        _ => a,
    }
}

impl Writer<'_> {
    /// Feature `f`'s value at row `r`'s issue: the row's own column, else the state (module
    /// doc). A non-finite state value counts as none.
    fn value_at_issue(&self, r: usize, f: &FeatureId) -> Option<f64> {
        if let Some(col) = self.rows().features.get(f) {
            return Some(col[r]);
        }
        let j = self.state_at_issue(r, f)?;
        Some(self.i.ctx.state.value[j]).filter(|v| v.is_finite())
    }

    /// Per feature, a column over `rs` of the value at issue (`fill(f)` where there is none),
    /// and per row the first feature (1-based) with no value.
    fn columns(
        &self,
        features: &[&FeatureId],
        rs: &[usize],
        fill: &dyn Fn(usize) -> f64,
    ) -> (Vec<Vec<f64>>, Vec<Option<u16>>) {
        let mut missing = vec![None; rs.len()];
        let mut cols = Vec::with_capacity(features.len());
        for (f, id) in features.iter().enumerate() {
            let code = u16::try_from(f + 1).unwrap_or(u16::MAX);
            let mut col = Vec::with_capacity(rs.len());
            for (p, &r) in rs.iter().enumerate() {
                let v = self.value_at_issue(r, id);
                if v.is_none() && missing[p].is_none() {
                    missing[p] = Some(code);
                }
                col.push(v.unwrap_or_else(|| fill(f)));
            }
            cols.push(col);
        }
        (cols, missing)
    }

    /// Marginal codes, a missing feature counting as out of support (fail closed), and the
    /// missing.
    /// The filled-in value only keeps `support_check` finite: `first_code` overrides it.
    fn marginal(&self, bins: &SupportBins, rs: &[usize]) -> Result<Coded, RunError> {
        if bins.features.is_empty() {
            return Ok((vec![0; rs.len()], vec![None; rs.len()]));
        }
        let ids: Vec<&FeatureId> = bins.features.iter().collect();
        let lo = &bins.summary.range_lo;
        let fill = |f: usize| lo.get(f).copied().filter(|x| x.is_finite()).unwrap_or(0.0);
        let (cols, missing) = self.columns(&ids, rs, &fill);
        let refs: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
        let codes = support_check(&bins.summary, &refs, &bins.params)?;
        let codes = codes
            .into_iter()
            .zip(&missing)
            .map(|(c, m)| first_code(c, *m));
        Ok((codes.collect(), missing))
    }

    /// Pair codes (`j + 1`), a pair with a missing value counting as out of range.
    fn pair_codes(
        &self,
        bins: &SupportBins,
        ps: &PairSummary,
        rs: &[usize],
    ) -> Result<Coded, RunError> {
        if bins.pairs.is_empty() {
            return Ok((vec![0; rs.len()], vec![None; rs.len()]));
        }
        let flat: Vec<&FeatureId> = bins.pairs.iter().flat_map(|(a, c)| [a, c]).collect();
        let (cols, missing) = self.columns(&flat, rs, &|_| 0.0);
        let pairs: Vec<(&[f64], &[f64])> = cols
            .chunks(2)
            .map(|c| (c[0].as_slice(), c[1].as_slice()))
            .collect();
        // Flat column `m` (1-based) belongs to pair `ceil(m / 2)`.
        let missing: Vec<Option<u16>> = missing
            .into_iter()
            .map(|m| m.map(|m| m.div_ceil(2)))
            .collect();
        let codes = support_pairs_check(ps, &pairs)?;
        let codes = codes
            .into_iter()
            .zip(&missing)
            .map(|(c, m)| first_code(c, *m));
        Ok((codes.collect(), missing))
    }

    fn unfitted(&mut self, target: &str, n: usize) {
        self.out.findings.push(Finding {
            check: CheckCode::SupportUnfitted,
            target: Some(TargetId::from(target)),
            producer: Some(self.rows().producer.clone()),
            series: None,
            t: None,
            count: n as u64,
            value: None,
        });
    }

    /// One (target, model version) group's violations. No bins is `0`, with `SupportUnfitted`
    /// when the stage declares a binned (C/M/A) feature or `support_pairs`; pairs declared with
    /// no pair summary are marginal only, plus `SupportUnfitted`.
    fn support_group(
        &mut self,
        target: &str,
        version: &str,
        rs: &[usize],
    ) -> Result<Vec<u16>, RunError> {
        let stage = self.targets[target].stage;
        let pairs_declared = !stage.support_pairs.is_empty();
        let binned = [&stage.context, &stage.state, &stage.action]
            .iter()
            .any(|l| !l.is_empty());
        if !binned && !pairs_declared {
            // Nothing to check: bins fitted for this producer on another stage do not apply.
            return Ok(vec![0; rs.len()]);
        }
        let producer = &*self.rows().producer;
        let found = self
            .i
            .ctx
            .support
            .iter()
            .find(|b| &*b.producer == producer && &*b.model_version == version);
        let Some(bins) = found else {
            self.unfitted(target, rs.len());
            return Ok(vec![0; rs.len()]);
        };
        let (marginal, mut missing) = self.marginal(bins, rs)?;
        let codes = match (&bins.pair_summary, pairs_declared) {
            (Some(ps), true) => {
                let (pairs, pair_missing) = self.pair_codes(bins, ps, rs)?;
                missing
                    .iter_mut()
                    .zip(pair_missing)
                    .for_each(|(m, p)| *m = m.or(p));
                let f = u16::try_from(bins.features.len())
                    .map_err(|_| KernelError::Param("at most 65,534 features"))?;
                combine_violations(&marginal, &pairs, f)?
            }
            (None, true) => {
                self.unfitted(target, rs.len());
                marginal
            }
            (_, false) => marginal,
        };
        for (&r, m) in rs.iter().zip(&missing) {
            if m.is_some() {
                self.finding(CheckCode::StateMissing, r, None);
            }
        }
        Ok(codes)
    }

    /// Support violations of the `live` rows, in their order, with a `SupportViolation`
    /// finding per violating row.
    pub(super) fn support(&mut self, live: &[usize]) -> Result<Vec<u16>, RunError> {
        let rows = self.rows();
        let mut groups: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
        for (p, &r) in live.iter().enumerate() {
            let key = (&*rows.target[r].0, &*rows.model_version[r]);
            groups.entry(key).or_default().push(p);
        }
        let mut out = vec![0u16; live.len()];
        for ((target, version), pos) in groups {
            let rs: Vec<usize> = pos.iter().map(|&p| live[p]).collect();
            let codes = self.support_group(target, version, &rs)?;
            pos.into_iter().zip(codes).for_each(|(p, c)| out[p] = c);
        }
        for (&r, &c) in live.iter().zip(&out) {
            if c > 0 {
                self.finding(CheckCode::SupportViolation, r, Some(f64::from(c)));
            }
        }
        Ok(out)
    }
}
