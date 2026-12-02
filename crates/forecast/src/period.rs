//! Calendar buckets: stepping a date one period on, and closing the gaps in a series.

use chrono::{Duration, NaiveDate};

use crate::Granularity;

/// Zero-fill missing periods so the series is uniformly spaced.
///
/// MSTL treats the array as uniformly spaced regardless of the timestamps, so
/// sparse warehouse output would misalign the seasonal index. Walking the
/// LOCAL calendar keeps 23- and 25-hour DST days as exactly one bucket each.
/// Returns `(date, value, imputed)`; `imputed` marks a bucket the warehouse
/// never returned. Downstream that flag is load-bearing, not cosmetic: an
/// invented `0.0` must not count as evidence about what the metric normally
/// does, or one gap drags a seasonal phase's floor to zero and swallows every
/// real drop in that phase.
pub fn fill_gaps(
    rows: Vec<(NaiveDate, f64)>,
    granularity: Granularity,
) -> Vec<(NaiveDate, f64, bool)> {
    use std::collections::HashMap;
    if rows.len() < 2 {
        return rows.into_iter().map(|(d, v)| (d, v, false)).collect();
    }
    let by_date: HashMap<NaiveDate, f64> = rows.iter().copied().collect();
    let first = rows.first().unwrap().0;
    let last = rows.last().unwrap().0;
    let mut out = Vec::new();
    let mut cur = first;
    while cur <= last {
        match by_date.get(&cur) {
            Some(value) => out.push((cur, *value, false)),
            None => out.push((cur, 0.0, true)),
        }
        cur = advance_period(cur, granularity);
    }
    out
}

pub fn advance_period(date: NaiveDate, granularity: Granularity) -> NaiveDate {
    use chrono::Datelike;
    match granularity {
        Granularity::Day => date + Duration::days(1),
        Granularity::Week => date + Duration::weeks(1),
        Granularity::Month => if date.month() == 12 {
            NaiveDate::from_ymd_opt(date.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(date.year(), date.month() + 1, 1)
        }
        .unwrap_or(date + Duration::days(31)),
    }
}
