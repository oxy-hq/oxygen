//! State at issue and the leakage check (design §11.1): see the module doc of
//! [`super`].

use super::plan::Writer;
use crate::batch::{FeatureId, SeriesKey, StateBatch};
use crate::checks::leak_issues;
use crate::error::IssueCode;
use crate::grain::step_start_utc_us;
use crate::rows::ProducerRows;
use crate::run_error::RunError;
use std::collections::BTreeMap;

/// `ctx.state` indexed by series, then feature.
pub(super) type StateIndex<'a> = BTreeMap<&'a SeriesKey, BTreeMap<&'a FeatureId, Vec<usize>>>;

/// When feature `f` of row `r` became available: its stamp, else `issued_at`.
pub(super) fn own_available_at(rows: &ProducerRows, f: &FeatureId, r: usize) -> i64 {
    rows.feature_available_at
        .get(f)
        .and_then(|col| col[r])
        .unwrap_or(rows.issued_at[r])
}

pub(super) fn index_state(s: &StateBatch) -> StateIndex<'_> {
    let mut idx: StateIndex<'_> = BTreeMap::new();
    for r in 0..s.len() {
        let by_feature = idx.entry(&s.series[r]).or_default();
        by_feature.entry(&s.feature[r]).or_default().push(r);
    }
    idx
}

impl Writer<'_> {
    /// The `ctx.state` row that is feature `f`'s value at row `r`'s issue (module doc).
    pub(super) fn state_at_issue(&self, r: usize, f: &FeatureId) -> Option<usize> {
        let s = self.i.ctx.state;
        let (cut, issued) = (self.keys[r].issue_step, self.rows().issued_at[r]);
        let rows = self.state.get(&self.keys[r].series)?.get(f)?;
        rows.iter()
            .copied()
            .filter(|&j| s.t[j] <= cut && self.available(r, j) <= issued)
            .max_by(|&a, &b| {
                s.t[a]
                    .cmp(&s.t[b])
                    .then(s.available_at[b].cmp(&s.available_at[a]))
            })
    }

    /// When state row `j` became available to this producer: its stored `available_at`, or
    /// sooner by the producer's declared `available_lag` (design §11.1).
    fn available(&self, r: usize, j: usize) -> i64 {
        let s = self.i.ctx.state;
        let Some(lag) = self.producer.available_lag.get(&*s.feature[j].0) else {
            return s.available_at[j];
        };
        let lag_us = i64::try_from(lag.as_micros()).unwrap_or(i64::MAX);
        let next = step_start_utc_us(&self.target(r).grain, s.t[j].saturating_add(1));
        s.available_at[j].min(next.saturating_add(lag_us))
    }

    /// The latest availability among row `r`'s own feature inputs (an unstamped one is seen
    /// at `issued_at`); `i64::MIN` for a row that carries none.
    fn own_available(&self, r: usize) -> i64 {
        let rows = self.rows();
        rows.features
            .keys()
            .map(|f| own_available_at(rows, f, r))
            .max()
            .unwrap_or(i64::MIN)
    }

    pub(super) fn no_leak(&mut self, live: Vec<usize>) -> Result<Vec<usize>, RunError> {
        let avail: Vec<i64> = live.iter().map(|&r| self.own_available(r)).collect();
        let issued: Vec<i64> = live.iter().map(|&r| self.rows().issued_at[r]).collect();
        let mut leaked = vec![false; live.len()];
        for issue in leak_issues(&avail, &issued)? {
            leaked[issue.row as usize] = true;
            self.reject(live[issue.row as usize], IssueCode::Leak)?;
        }
        Ok(live
            .into_iter()
            .zip(leaked)
            .filter_map(|(r, l)| (!l).then_some(r))
            .collect())
    }
}
