//! A world's grain step in its own timezone: UTC micros to a step count and back.
//!
//! Steps count from 1970-01-01 in local time. A week starts on Monday. A repeated DST hour is one
//! step; a local start inside a DST gap resolves to the first valid instant after it.
//!
//! [`to_step`] is monotone in the instant except where a fall-back transition crosses local
//! midnight (a zone that repeats 23:00–00:00): there the repeated hour maps back to the earlier
//! day for one hour.

use crate::error::{KResult, KernelError};
use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use oxy_airdynamic_wire::world::{GrainDef, Step};

const US_PER_S: i64 = 1_000_000;
const SECS_PER_HOUR: i64 = 3_600;
const SECS_PER_DAY: i64 = 86_400;
/// The longest DST gap searched for the first valid instant, in minutes.
const MAX_GAP_MIN: i64 = 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grain {
    pub step: Step,
    pub tz: Tz,
}

/// `timezone: None` means UTC; an unknown name is `Param`.
pub fn grain_of(g: &GrainDef) -> KResult<Grain> {
    let tz = match g.timezone.as_deref() {
        None => Tz::UTC,
        Some(name) => name
            .parse::<Tz>()
            .map_err(|_| KernelError::Param("unknown timezone"))?,
    };
    Ok(Grain { step: g.step, tz })
}

fn epoch() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or(NaiveDateTime::MIN)
}

/// Instants are clamped to about +-190 000 years so adding a zone offset cannot leave chrono's range.
const MAX_ABS_US: i64 = 6_000_000_000_000_000_000;
const MAX_ABS_SECS: i64 = MAX_ABS_US / US_PER_S;

fn utc_of(us: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp_micros(us.clamp(-MAX_ABS_US, MAX_ABS_US))
        .unwrap_or(DateTime::<Utc>::UNIX_EPOCH)
}

/// The step holding the instant `utc_us`, in the grain's timezone.
pub fn to_step(g: &Grain, utc_us: i64) -> i64 {
    local_to_step(g, utc_of(utc_us).with_timezone(&g.tz).naive_local())
}

/// The step holding the local wall-clock time `local`, in the grain's timezone: the arithmetic
/// [`to_step`] does after converting. It needs no instant, so a local time inside a DST gap
/// (a zone that skips midnight) still has the step of its day.
pub fn local_to_step(g: &Grain, local: NaiveDateTime) -> i64 {
    let secs = local.signed_duration_since(epoch()).num_seconds();
    match g.step {
        Step::Hour => secs.div_euclid(SECS_PER_HOUR),
        Step::Day => secs.div_euclid(SECS_PER_DAY),
        Step::Week => (secs.div_euclid(SECS_PER_DAY) + 3).div_euclid(7),
    }
}

/// The local wall-clock start of `step` (its period start in the grain's zone, which a DST gap
/// may skip), saturating outside the representable range.
pub fn step_local_start(g: &Grain, step: i64) -> NaiveDateTime {
    let (unit_s, offset_days) = match g.step {
        Step::Hour => (SECS_PER_HOUR, 0),
        Step::Day => (SECS_PER_DAY, 0),
        Step::Week => (7 * SECS_PER_DAY, -3),
    };
    let secs = step
        .saturating_mul(unit_s)
        .saturating_add(offset_days * SECS_PER_DAY)
        .clamp(-MAX_ABS_SECS, MAX_ABS_SECS);
    Duration::try_seconds(secs)
        .and_then(|d| epoch().checked_add_signed(d))
        .unwrap_or(if secs < 0 {
            NaiveDateTime::MIN
        } else {
            NaiveDateTime::MAX
        })
}

fn resolve(tz: &Tz, naive: NaiveDateTime) -> Option<i64> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(t) => Some(t.timestamp_micros()),
        LocalResult::Ambiguous(first, _) => Some(first.timestamp_micros()),
        LocalResult::None => None,
    }
}

/// The first UTC instant of `step`: the earlier of a repeated hour, the first valid instant after a gap.
pub fn step_start_utc_us(g: &Grain, step: i64) -> i64 {
    let naive = step_local_start(g, step);
    if let Some(t) = resolve(&g.tz, naive) {
        return t;
    }
    (1..=MAX_GAP_MIN)
        .filter_map(|m| naive.checked_add_signed(Duration::minutes(m)))
        .find_map(|n| resolve(&g.tz, n))
        .unwrap_or(if naive < epoch() { i64::MIN } else { i64::MAX })
}

/// Whole steps that cover `d`, rounding up: day = 86 400 s, hour = 3 600 s, week = 7 days.
pub fn steps_ceil(g: &Grain, d: std::time::Duration) -> i64 {
    let unit_s: u128 = match g.step {
        Step::Hour => SECS_PER_HOUR,
        Step::Day => SECS_PER_DAY,
        Step::Week => 7 * SECS_PER_DAY,
    } as u128;
    let unit_ns = unit_s * (US_PER_S as u128) * 1_000;
    i64::try_from(d.as_nanos().div_ceil(unit_ns)).unwrap_or(i64::MAX)
}
