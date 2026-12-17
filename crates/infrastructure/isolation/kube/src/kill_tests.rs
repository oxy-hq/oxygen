use super::*;

#[test]
fn the_marker_is_an_argument_never_part_of_the_script() {
    let id = "11111111-2222-3333-4444-555555555555";
    let argv = kill_argv(id);
    assert_eq!(argv.last().map(String::as_str), Some(id));
    assert_eq!(argv[argv.len() - 2], "sh", "$0 of the script");
    assert!(
        !argv[..argv.len() - 1].iter().any(|a| a.contains(id)),
        "{argv:?}"
    );
    assert!(argv.iter().any(|a| a == KILL_SCRIPT));
}

#[test]
fn the_script_matches_the_marker_exactly_and_scans_twice() {
    assert!(KILL_SCRIPT.contains(&format!("grep -qx \"{EXEC_MARKER}=$1\"")));
    assert!(KILL_SCRIPT.starts_with("for round in 1 2;"));
    assert!(KILL_SCRIPT.contains("kill -KILL"));
}
