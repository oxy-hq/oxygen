use super::*;

#[test]
fn the_window_falls_back_to_a_day_on_a_bad_value() {
    assert_eq!(parse_window_hours(None), 24);
    assert_eq!(parse_window_hours(Some(" ")), 24);
    assert_eq!(parse_window_hours(Some("72")), 72);
    for bad in ["0", "-3", "1.5", "a day"] {
        assert_eq!(parse_window_hours(Some(bad)), 24, "{bad}");
    }
}

#[test]
fn a_bad_value_trips_the_warning_latch_once_and_a_good_one_never_does() {
    let warned = std::sync::Once::new();
    for ok in [None, Some(""), Some("72")] {
        parse_window_hours_warning(ok, &warned);
        assert!(!warned.is_completed(), "{ok:?} must not warn");
    }
    assert_eq!(parse_window_hours_warning(Some("a day"), &warned), 24);
    assert!(warned.is_completed());
    // Later bad values keep the fallback and stay quiet (`call_once` is a no-op).
    assert_eq!(parse_window_hours_warning(Some("0"), &warned), 24);
}
