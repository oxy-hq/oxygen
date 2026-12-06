use super::*;

fn sandbox(handle: &str) -> AppEnvironment {
    AppEnvironment::Dev {
        handle: handle.into(),
    }
}

/// With no branch, declared files are named — and so is how to get one.
#[test]
fn with_no_branch_declared_oltp_migrations_are_named_in_a_warning() {
    assert_eq!(oltp_warning(&sandbox("a1"), 0), None);
    let warning = oltp_warning(&sandbox("a1"), 2).expect("a warning");
    assert!(
        warning.starts_with("2 OLTP migration file(s) were not applied"),
        "{warning}"
    );
    assert!(warning.contains("dev-a1"), "{warning}");
    assert!(
        warning.contains("oxyc oltp provision --branch staging"),
        "{warning}"
    );
}
