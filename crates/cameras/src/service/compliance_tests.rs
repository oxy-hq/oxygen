use super::*;
use chrono::TimeZone;

#[test]
fn parse_ducklake_ts_handles_every_shape_we_see_in_the_wild() {
    // Expected value built once via chrono so we don't hand-compute
    // the epoch.
    let expect = Utc.with_ymd_and_hms(2026, 5, 28, 0, 55, 40).unwrap();

    // Naive SQL-style (what DuckLake actually returns over pgwire —
    // the shape that triggered the original `premature end of input`
    // bug on the Compliance tab read path).
    assert_eq!(parse_ducklake_ts("2026-05-28 00:55:40"), Some(expect));

    // With fractional seconds.
    let expect_ms = Utc
        .with_ymd_and_hms(2026, 5, 28, 0, 55, 40)
        .unwrap()
        .with_timezone(&Utc)
        + chrono::Duration::milliseconds(123);
    assert_eq!(
        parse_ducklake_ts("2026-05-28 00:55:40.123"),
        Some(expect_ms)
    );

    // RFC 3339 (what our INSERT path writes via sql_ts).
    assert_eq!(parse_ducklake_ts("2026-05-28T00:55:40Z"), Some(expect));

    // SQL-style with offset variants — they're all the same instant
    // in UTC, just rendered differently.
    for shape in [
        "2026-05-28 00:55:40+00",
        "2026-05-28 00:55:40+0000",
        "2026-05-28 00:55:40+00:00",
    ] {
        assert_eq!(parse_ducklake_ts(shape), Some(expect), "shape: {shape}");
    }

    // Garbage stays None instead of panicking.
    assert!(parse_ducklake_ts("not a timestamp").is_none());
    assert!(parse_ducklake_ts("").is_none());
}
