use super::*;

#[test]
fn a_run_end_says_its_status() {
    assert_eq!(RunEnd::succeeded().status, "succeeded");
    let f = RunEnd::failed("state_conflict", "x");
    assert_eq!(
        (f.status, f.error_code.as_deref()),
        ("failed", Some("state_conflict"))
    );
    assert_eq!(RunEnd::superseded("epoch_moved", "y").status, "superseded");
}
