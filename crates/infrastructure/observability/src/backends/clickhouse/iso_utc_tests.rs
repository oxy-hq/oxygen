use super::iso_utc;

/// Regression guard for the "Invalid time value" trace crash: serving
/// timestamps must render as ISO-8601 **UTC** (`…Z`, forced `'UTC'` tz) so
/// the frontend `new Date(…)` parses them as UTC rather than browser-local.
#[test]
fn renders_iso_8601_utc_with_zulu_suffix() {
    assert_eq!(
        iso_utc("timestamp"),
        "formatDateTime(timestamp, '%Y-%m-%dT%H:%i:%S.%fZ', 'UTC')"
    );
}

/// Regression guard for the "spans don't fit the waterfall" bug: minutes
/// MUST use `%i`. ClickHouse's `%M` is the full month name (e.g. `July`),
/// which yields an unparseable `…T14:July:00…Z` timestamp → `NaN` offsets →
/// a zero trace-total → collapsed waterfall bars. Verified against
/// ClickHouse 25.12: `%M` emits the month name, `%i` emits the minute.
#[test]
fn uses_minute_specifier_not_month_name() {
    let sql = iso_utc("timestamp");
    assert!(sql.contains("%H:%i:%S"), "minutes must use %i, got: {sql}");
    assert!(
        !sql.contains("%M"),
        "%M is the month name in ClickHouse's formatDateTime, not minutes: {sql}"
    );
}
