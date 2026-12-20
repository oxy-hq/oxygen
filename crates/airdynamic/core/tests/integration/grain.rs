use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::grain::{
    Grain, grain_of, local_to_step, step_start_utc_us, steps_ceil, to_step,
};
use oxy_airdynamic_wire::world::{GrainDef, Step};
use proptest::prelude::*;
use std::time::Duration;

fn la(step: Step) -> Grain {
    grain(step, "America/Los_Angeles")
}

fn grain(step: Step, tz: &str) -> Grain {
    grain_of(&GrainDef {
        entity: "e".into(),
        time: "t".into(),
        step,
        timezone: Some(tz.into()),
    })
    .unwrap()
}

/// Microseconds of an RFC 3339 instant.
fn us(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s)
        .unwrap()
        .timestamp_micros()
}

#[test]
fn la_day_boundaries() {
    let g = la(Step::Day);
    assert_eq!(to_step(&g, us("2026-03-08T07:59:59Z")), 20_519);
    assert_eq!(to_step(&g, us("2026-03-08T08:00:00Z")), 20_520);
    assert_eq!(step_start_utc_us(&g, 20_521), us("2026-03-09T07:00:00Z"));
    assert_eq!(
        step_start_utc_us(&g, 20_521) - step_start_utc_us(&g, 20_520),
        23 * 3_600 * 1_000_000
    );
}

#[test]
fn a_local_midnight_in_a_dst_gap_keeps_its_day() {
    use chrono::{NaiveDate, TimeZone};
    let g = grain(Step::Day, "America/Santiago");
    let midnight = NaiveDate::from_ymd_opt(2026, 9, 6)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    assert!(
        g.tz.from_local_datetime(&midnight).earliest().is_none(),
        "a gap"
    );
    let day = to_step(&g, us("2026-09-06T12:00:00Z"));
    assert_eq!(local_to_step(&g, midnight), day);
    assert_eq!(day, 20_702);
}

#[test]
fn issued_near_local_midnight() {
    // 23:30 local on 2026-06-10 (PDT = UTC-7) for the next local day.
    let g = la(Step::Day);
    let issued = us("2026-06-11T06:30:00Z");
    let target = us("2026-06-11T07:00:00Z"); // local midnight of the next day
    assert_eq!(to_step(&g, target) - to_step(&g, issued), 1);
}

#[test]
fn week_starts_monday() {
    let g = grain(Step::Week, "UTC");
    let mon = to_step(&g, us("2026-12-14T00:00:00Z"));
    assert_eq!(to_step(&g, us("2026-12-20T23:59:59Z")), mon);
    assert_eq!(to_step(&g, us("2026-12-21T00:00:00Z")), mon + 1);
    assert_eq!(step_start_utc_us(&g, mon), us("2026-12-14T00:00:00Z"));
}

#[test]
fn fall_back_hour() {
    let g = la(Step::Hour);
    let first = us("2026-11-01T08:30:00Z"); // 01:30 PDT
    let second = us("2026-11-01T09:30:00Z"); // 01:30 PST
    assert_eq!(to_step(&g, first), to_step(&g, second));
    assert_eq!(
        step_start_utc_us(&g, to_step(&g, first)),
        us("2026-11-01T08:00:00Z")
    );
}

#[test]
fn spring_forward_hour() {
    let g = la(Step::Hour);
    let three = us("2026-03-08T10:00:00Z"); // 03:00 PDT
    let one = to_step(&g, us("2026-03-08T09:30:00Z")); // 01:30 PST
    let skipped = one + 1; // local 02:00, which does not exist
    assert_eq!(step_start_utc_us(&g, skipped), three);
    assert_eq!(to_step(&g, three), skipped + 1);
}

#[test]
fn steps_ceil_rounds_up() {
    let h = Duration::from_secs(3_600);
    assert_eq!(steps_ceil(&grain(Step::Hour, "UTC"), h), 1);
    assert_eq!(
        steps_ceil(&grain(Step::Hour, "UTC"), h + Duration::from_nanos(1)),
        2
    );
    assert_eq!(
        steps_ceil(&grain(Step::Day, "UTC"), Duration::from_secs(86_401)),
        2
    );
    assert_eq!(
        steps_ceil(&grain(Step::Week, "UTC"), Duration::from_secs(7 * 86_400)),
        1
    );
    assert_eq!(steps_ceil(&grain(Step::Week, "UTC"), Duration::ZERO), 0);
}

#[test]
fn grain_of_defaults_and_refuses() {
    let mut d = GrainDef {
        entity: "e".into(),
        time: "t".into(),
        step: Step::Day,
        timezone: None,
    };
    assert_eq!(grain_of(&d).unwrap().tz, chrono_tz::UTC);
    d.timezone = Some("Mars/Olympus".into());
    assert!(matches!(grain_of(&d), Err(KernelError::Param(_))));
}

/// Whether local step `s` has a start instant (not inside a DST gap).
fn exists_locally(g: &Grain, s: i64) -> bool {
    use chrono::{Duration as D, NaiveDate, TimeZone};
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    let naive = match g.step {
        Step::Hour => epoch + D::hours(s),
        Step::Day => epoch + D::days(s),
        Step::Week => epoch + D::days(s * 7 - 3),
    };
    !matches!(g.tz.from_local_datetime(&naive), chrono::LocalResult::None)
}

fn zone() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["UTC", "America/Los_Angeles", "Australia/Lord_Howe"])
}

fn step() -> impl Strategy<Value = Step> {
    prop::sample::select(vec![Step::Hour, Step::Day, Step::Week])
}

proptest! {
    #[test]
    fn start_round_trips(z in zone(), st in step(), us0 in 0i64..4_000_000_000_000_000) {
        let g = grain(st, z);
        let s = to_step(&g, us0);
        if exists_locally(&g, s) {
            prop_assert_eq!(to_step(&g, step_start_utc_us(&g, s)), s);
        }
    }

    #[test]
    fn to_step_is_monotone(z in zone(), st in step(), a in 0i64..4_000_000_000_000_000, d in 0i64..40_000_000_000_000) {
        let g = grain(st, z);
        prop_assert!(to_step(&g, a) <= to_step(&g, a + d));
    }
}

#[test]
fn extreme_inputs_saturate_without_panic() {
    for st in [Step::Hour, Step::Day, Step::Week] {
        let g = la(st);
        let (lo, hi) = (to_step(&g, i64::MIN), to_step(&g, i64::MAX));
        assert!(lo < 0 && hi > 0 && lo < hi);
        assert!(step_start_utc_us(&g, i64::MIN) < 0);
        assert!(step_start_utc_us(&g, i64::MAX) > 0);
        assert!(step_start_utc_us(&g, lo) <= step_start_utc_us(&g, hi));
    }
}
