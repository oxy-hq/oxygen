//! The bucket grid a join group shares: step 0 is the oldest bucket of the window, so a
//! mask index and a residual index name the same date for every input and entity.

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Timelike};
use oxy_decision::spec::StepUnit;

/// `len` consecutive buckets of `unit` from `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub unit: StepUnit,
    pub start: NaiveDateTime,
    pub len: usize,
}

pub fn step(unit: StepUnit) -> Duration {
    match unit {
        StepUnit::Hour => Duration::hours(1),
        StepUnit::Day => Duration::days(1),
        StepUnit::Week => Duration::weeks(1),
    }
}

/// The start of the bucket holding `t` (a week starts on Monday, as SQL truncates it).
pub fn floor(unit: StepUnit, t: NaiveDateTime) -> NaiveDateTime {
    let midnight = t.date().and_time(NaiveTime::MIN);
    match unit {
        StepUnit::Hour => midnight + Duration::hours(i64::from(t.hour())),
        StepUnit::Day => midnight,
        StepUnit::Week => {
            midnight - Duration::days(i64::from(t.date().weekday().num_days_from_monday()))
        }
    }
}

impl Grid {
    /// The `len` complete buckets before the one holding `as_of` (the current bucket is
    /// incomplete, so it is never history).
    pub fn history(unit: StepUnit, as_of: NaiveDateTime, len: usize) -> Self {
        let end = floor(unit, as_of);
        Self {
            unit,
            start: end - step(unit) * len as i32,
            len,
        }
    }

    /// The `len` buckets from the one holding `as_of`: the horizon.
    pub fn future(unit: StepUnit, as_of: NaiveDateTime, len: usize) -> Self {
        Self {
            unit,
            start: floor(unit, as_of),
            len,
        }
    }

    pub fn at(&self, i: usize) -> NaiveDateTime {
        self.start + step(self.unit) * i as i32
    }

    /// `[start, end)`.
    pub fn period(&self) -> (NaiveDateTime, NaiveDateTime) {
        (self.start, self.at(self.len))
    }

    /// The step holding `t`, when it is inside the grid.
    pub fn index(&self, t: NaiveDateTime) -> Option<usize> {
        let t = floor(self.unit, t);
        if t < self.start {
            return None;
        }
        let i = ((t - self.start).num_seconds() / step(self.unit).num_seconds()) as usize;
        (i < self.len).then_some(i)
    }

    /// `rows` placed on the grid: `None` for a bucket the series did not return; rows
    /// outside the grid are dropped.
    pub fn align(&self, rows: &[(NaiveDateTime, f64)]) -> Vec<Option<f64>> {
        let mut out = vec![None; self.len];
        for (t, v) in rows {
            if let Some(i) = self.index(*t) {
                out[i] = Some(*v);
            }
        }
        out
    }

    /// The latest bucket of `rows` inside the grid.
    pub fn latest(&self, rows: &[(NaiveDateTime, f64)]) -> Option<NaiveDateTime> {
        (rows.iter())
            .filter_map(|(t, _)| self.index(*t).map(|i| self.at(i)))
            .max()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(d: u32, h: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, d)
            .unwrap()
            .and_hms_opt(h, 30, 0)
            .unwrap()
    }

    fn day(d: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, d)
            .unwrap()
            .and_time(NaiveTime::MIN)
    }

    #[test]
    fn history_ends_before_the_current_bucket() {
        let g = Grid::history(StepUnit::Day, at(9, 15), 3);
        assert_eq!(g.start, day(6));
        assert_eq!(g.index(at(8, 23)), Some(2));
        assert_eq!(g.index(at(9, 0)), None);
        assert_eq!(g.index(at(5, 23)), None);
        let w = Grid::history(StepUnit::Week, at(11, 1), 2);
        // 2026-11-11 is a Wednesday; its week starts Monday 9th.
        assert_eq!(w.period(), (day(9) - Duration::weeks(2), day(9)));
        let h = Grid::future(StepUnit::Hour, at(9, 15), 2);
        assert_eq!(h.start, day(9) + Duration::hours(15));
    }

    #[test]
    fn align_places_rows_on_their_step() {
        let g = Grid::history(StepUnit::Day, at(9, 0), 4);
        let rows = [(at(6, 0), 1.0), (at(8, 0), 3.0), (at(1, 0), 9.0)];
        assert_eq!(g.align(&rows), vec![None, Some(1.0), None, Some(3.0)]);
        assert_eq!(g.latest(&rows), Some(g.at(3)));
    }
}
