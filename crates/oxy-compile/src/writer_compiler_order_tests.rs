use super::compiler_is_older;

const OURS: &str = "oxy-compile/0.5.158";

#[test]
fn a_lower_schema_version_is_older_whatever_the_compiler() {
    assert!(compiler_is_older(1, "oxy-compile/9.9.9", 2, OURS));
    assert!(!compiler_is_older(3, "oxy-compile/0.0.1", 2, OURS));
}

#[test]
fn at_the_same_schema_version_the_lower_release_is_older() {
    assert!(compiler_is_older(2, "oxy-compile/0.5.157", 2, OURS));
    // Numeric, not textual: 0.5.99 is older than 0.5.158.
    assert!(compiler_is_older(2, "oxy-compile/0.5.99", 2, OURS));
    assert!(compiler_is_older(2, "oxy-compile/0.4.999", 2, OURS));
    assert!(!compiler_is_older(2, "oxy-compile/0.5.159", 2, OURS));
    assert!(!compiler_is_older(2, "oxy-compile/0.6.0", 2, OURS));
}

#[test]
fn the_same_stamp_is_not_older_and_a_pre_release_is_compared_by_its_core() {
    assert!(!compiler_is_older(2, OURS, 2, OURS));
    assert!(!compiler_is_older(2, "oxy-compile/0.5.158-rc.1", 2, OURS));
    assert!(compiler_is_older(2, "oxy-compile/0.5.157-rc.1", 2, OURS));
}

#[test]
fn a_stamp_that_is_not_a_version_is_older_than_one_that_is() {
    for odd in [
        "test",
        "",
        "oxy-compile/",
        "oxy-compile/0.5",
        "oxy-compile/a.b.c",
    ] {
        assert!(compiler_is_older(2, odd, 2, OURS), "{odd:?}");
    }
    assert!(!compiler_is_older(2, OURS, 2, "test"));
}
