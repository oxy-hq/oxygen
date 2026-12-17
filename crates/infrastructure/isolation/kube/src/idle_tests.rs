use super::*;

#[test]
fn the_reaper_is_pushed_every_third_of_the_idle_timeout() {
    assert_eq!(tick_every(Duration::from_secs(30)), Duration::from_secs(10));
    assert_eq!(
        tick_every(Duration::from_secs(900)),
        Duration::from_secs(300)
    );
    // Never a busy loop.
    assert_eq!(tick_every(Duration::from_millis(300)), MIN_TICK);
}
