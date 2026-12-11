//! What a GB-month of custom-app storage is: the arithmetic over a sample
//! series. The reads that feed it are the callers' (`oxy-custom-apps`'
//! `storage::metering::meter_org`, the billing path, and `oxy-api-observability`'s
//! fleet rollup). One definition, so the two can never disagree about an app
//! created mid-period.
//!
//! ## Why an average and not a peak
//!
//! Storage is a *rate* — bytes held over time — so the billable quantity is the
//! integral, not any single reading. Billing the peak would charge an app that
//! wrote a 5 GB export and deleted it an hour later for a full month of 5 GB.
//! Billing the end-of-period value would let anyone zero their invoice by
//! deleting on the last day. Vercel Blob resolves this the same way: snapshot
//! periodically, average over the month.
//!
//! ## Time-weighted, not a plain mean of samples
//!
//! A plain mean over an app's own samples silently over-bills a **mid-period**
//! app: an app created on the 28th has only a few samples, all at its real size,
//! and averaging just those reports that size as if it had been held all month.
//!
//! So each sample is treated as a step held until the next one (and the last
//! until the period ends), the area under that step function is summed, and the
//! total is divided by the **whole period**. An app present for half the period
//! contributes half its bytes, which is what actually happened.
//!
//! To get the value at `period_start` right, the sample immediately *before* the
//! window is fetched too — otherwise every period would under-count its opening
//! stretch, and a long-lived app would be billed as if it materialized at its
//! first in-window sample.

use chrono::{DateTime, FixedOffset};

/// How far before `period_start` to look for the carry-forward reading that sets
/// the opening value. Long enough that any app the sweeper has touched recently
/// is covered, short enough that metering one month never scans a year of
/// samples. Every reader that feeds [`time_weighted_average_bytes`] bounds its
/// opening read at this, so none meters an app off a stale reading.
pub const SAMPLE_LOOKBACK_DAYS: i64 = 45;

/// A `(timestamp, bytes)` reading.
pub type Sample = (DateTime<FixedOffset>, i64);

/// Integrate a step function over `[start, end)` and divide by its width.
///
/// `samples` must be sorted ascending. Readings at or before `start` establish
/// the opening value; readings after `end` are ignored.
pub fn time_weighted_average_bytes(
    samples: &[Sample],
    start: DateTime<FixedOffset>,
    end: DateTime<FixedOffset>,
) -> f64 {
    let total_secs = (end - start).num_seconds();
    if total_secs <= 0 || samples.is_empty() {
        return 0.0;
    }

    // Opening value: the last reading at or before `start`. Without this an app
    // that existed all period but wasn't sampled exactly at `start` loses its
    // opening stretch.
    let mut current: Option<i64> = samples
        .iter()
        .rev()
        .find(|(t, _)| *t <= start)
        .map(|(_, b)| *b);
    let mut cursor = start;
    let mut area: f64 = 0.0;

    for &(at, bytes) in samples.iter() {
        if at <= start {
            continue;
        }
        let boundary = at.min(end);
        if let Some(held) = current {
            let secs = (boundary - cursor).num_seconds().max(0);
            area += held as f64 * secs as f64;
        }
        cursor = boundary;
        current = Some(bytes);
        if cursor >= end {
            break;
        }
    }

    // The final reading holds until the period ends.
    if let Some(held) = current
        && cursor < end
    {
        area += held as f64 * (end - cursor).num_seconds() as f64;
    }

    area / total_secs as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    const BYTES_PER_GIB: f64 = (1024 * 1024 * 1024) as f64;

    const GIB: i64 = 1024 * 1024 * 1024;

    /// A June instant. June has 30 days — `t(31, _)` would be `LocalResult::None`
    /// and panic, which is why the period ends at [`july_1`] rather than "day 31".
    fn t(day: u32, hour: u32) -> DateTime<FixedOffset> {
        Utc.with_ymd_and_hms(2026, 6, day, hour, 0, 0)
            .unwrap()
            .into()
    }

    fn july_1() -> DateTime<FixedOffset> {
        Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap().into()
    }

    /// All of June: 30 days, half-open `[Jun 1, Jul 1)`.
    fn period() -> (DateTime<FixedOffset>, DateTime<FixedOffset>) {
        (t(1, 0), july_1())
    }

    #[test]
    fn a_constant_size_held_all_period_averages_to_itself() {
        let (start, end) = period();
        let samples = vec![
            (t(1, 0), 10 * GIB),
            (t(15, 0), 10 * GIB),
            (t(30, 0), 10 * GIB),
        ];
        let avg = time_weighted_average_bytes(&samples, start, end);
        assert!((avg - (10 * GIB) as f64).abs() < 1.0, "got {avg}");
    }

    #[test]
    fn a_spike_is_billed_for_its_duration_not_its_height() {
        // 0 bytes all month, 30 GiB for the final day. Billing the PEAK would
        // charge 30 GiB-months; the honest answer is ~1 GiB-month.
        let (start, end) = period();
        let samples = vec![(t(1, 0), 0), (t(30, 0), 30 * GIB)];
        let avg = time_weighted_average_bytes(&samples, start, end);
        let gib = avg / BYTES_PER_GIB;
        assert!((gib - 1.0).abs() < 0.05, "expected ~1 GiB-month, got {gib}");
    }

    #[test]
    fn deleting_everything_at_the_end_does_not_zero_the_bill() {
        // 30 GiB held for 29 days then deleted. End-of-period billing would
        // charge nothing, which is the obvious way to game a naive meter.
        let (start, end) = period();
        let samples = vec![(t(1, 0), 30 * GIB), (t(30, 0), 0)];
        let gib = time_weighted_average_bytes(&samples, start, end) / BYTES_PER_GIB;
        assert!(gib > 28.0, "expected ~29 GiB-months, got {gib}");
    }

    #[test]
    fn a_mid_period_app_is_weighted_by_the_time_it_existed() {
        // Created on the 16th at 10 GiB: half a month, so ~5 GiB-months. A plain
        // mean over its own samples would have said 10 — the over-bill this
        // whole function exists to avoid.
        let (start, end) = period();
        let samples = vec![(t(16, 0), 10 * GIB), (t(25, 0), 10 * GIB)];
        let gib = time_weighted_average_bytes(&samples, start, end) / BYTES_PER_GIB;
        assert!((gib - 5.0).abs() < 0.2, "expected ~5 GiB-months, got {gib}");
    }

    #[test]
    fn a_reading_before_the_window_sets_the_opening_value() {
        // Last measured in May, unchanged since. The whole period is covered by
        // that carry-forward; without it the opening stretch would be free.
        let (start, end) = period();
        let before: DateTime<FixedOffset> =
            Utc.with_ymd_and_hms(2026, 5, 20, 0, 0, 0).unwrap().into();
        let samples = vec![(before, 8 * GIB)];
        let gib = time_weighted_average_bytes(&samples, start, end) / BYTES_PER_GIB;
        assert!((gib - 8.0).abs() < 0.01, "expected 8 GiB-months, got {gib}");
    }

    #[test]
    fn readings_after_the_window_are_ignored() {
        let (start, end) = period();
        let after: DateTime<FixedOffset> =
            Utc.with_ymd_and_hms(2026, 7, 15, 0, 0, 0).unwrap().into();
        let samples = vec![(t(1, 0), 2 * GIB), (after, 100 * GIB)];
        let gib = time_weighted_average_bytes(&samples, start, end) / BYTES_PER_GIB;
        assert!(
            (gib - 2.0).abs() < 0.01,
            "next period's data leaked in: {gib}"
        );
    }

    #[test]
    fn no_samples_meters_zero_rather_than_panicking() {
        let (start, end) = period();
        assert_eq!(time_weighted_average_bytes(&[], start, end), 0.0);
    }

    #[test]
    fn an_inverted_or_empty_period_is_zero_not_a_divide_by_zero() {
        let samples = vec![(t(1, 0), GIB)];
        assert_eq!(time_weighted_average_bytes(&samples, t(1, 0), t(1, 0)), 0.0);
        assert_eq!(
            time_weighted_average_bytes(&samples, july_1(), t(1, 0)),
            0.0
        );
    }

    #[test]
    fn irregular_sampling_does_not_bias_the_average() {
        // Ten readings clustered in one day plus one for the rest of the month.
        // A plain mean would be dominated by the cluster; time-weighting is not.
        let (start, end) = period();
        let mut samples: Vec<Sample> = (0..10).map(|h| (t(2, h), 100 * GIB)).collect();
        samples.insert(0, (t(1, 0), 0));
        samples.push((t(3, 0), 0));
        let gib = time_weighted_average_bytes(&samples, start, end) / BYTES_PER_GIB;
        // 100 GiB is held from Jun 2 00:00 until the Jun 3 reading — one day of
        // thirty, so 100/30 ≈ 3.33. A plain mean of these twelve readings would
        // say (100×10)/12 ≈ 83: the cluster would decide the invoice.
        assert!((gib - 3.33).abs() < 0.05, "expected ~3.33, got {gib}");
    }
}
