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
