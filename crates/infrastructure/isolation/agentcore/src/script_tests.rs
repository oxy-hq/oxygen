use std::time::Duration;

use super::*;

fn cmd(argv: &[&str]) -> Command {
    Command::new(argv.iter().copied(), Duration::from_millis(1500))
}

#[test]
fn quoting_survives_single_quotes_and_newlines() {
    assert_eq!(quote("a b"), "'a b'");
    assert_eq!(quote("it's"), r"'it'\''s'");
    assert_eq!(quote("x\ny"), "'x\ny'");
}

#[test]
fn the_script_carries_id_timeout_stdin_flag_env_and_argv_in_order() {
    let command = cmd(&["sh", "-c", "echo 'hi'"]).env("A", "one two");
    let script = run_script(&command, "id-1", true).unwrap();
    assert!(script.starts_with("bash -c '"));
    // 1.5 s rounds up to 2, plus the grace.
    assert!(
        script.contains(" oxy id-1 7 1 1 'A=one two' 'sh' '-c' 'echo '\\''hi'\\'''"),
        "{script}"
    );
}

#[test]
fn an_unstaged_command_says_so() {
    let script = run_script(&cmd(&["true"]), "x", false).unwrap();
    assert!(script.ends_with(" oxy x 7 0 0 'true'"), "{script}");
}

#[test]
fn a_malformed_command_is_refused_before_it_is_sent() {
    let refused = |c: Command| run_script(&c, "x", false).unwrap_err().refusal();
    assert_eq!(refused(cmd(&[])), Some(Refused::Request));
    assert_eq!(refused(cmd(&["-rf"])), Some(Refused::Request));
    assert_eq!(refused(cmd(&["A=b"])), Some(Refused::Request));
    assert_eq!(
        refused(cmd(&["true"]).env(EXEC_MARKER, "x")),
        Some(Refused::Request)
    );
}

#[test]
fn the_runner_answer_parses_from_either_stream_with_pty_line_ends() {
    let answer = "OXY1 rc=3\r\nOXY1 out=b3V0\r\nOXY1 err=ZXJy\r\n";
    let ran = parse(answer).unwrap();
    assert_eq!(ran.status, ExitStatus::Exited(3));
    assert_eq!(ran.stdout, b"out");
    assert_eq!(ran.stderr, b"err");
}

#[test]
fn empty_streams_are_empty() {
    let ran = parse("OXY1 rc=0\nOXY1 out=\nOXY1 err=\n").unwrap();
    assert!(ran.stdout.is_empty() && ran.stderr.is_empty());
}

#[test]
fn noise_around_the_answer_is_ignored_and_a_missing_answer_is_a_backend_error() {
    let ran = parse("bash: warning\nOXY1 rc=0\nOXY1 out=YQ==\nOXY1 err=\nmore").unwrap();
    assert_eq!(ran.stdout, b"a");
    assert!(matches!(parse("killed"), Err(IsolationError::Backend(_))));
    assert!(matches!(
        parse("OXY1 rc=0\nOXY1 out=!!\nOXY1 err="),
        Err(IsolationError::Backend(_))
    ));
}

#[test]
fn the_killer_takes_the_marker_as_an_argument_only() {
    let script = kill_script("abc");
    assert!(script.ends_with(" oxy 'abc'"));
    assert!(KILLER.contains(EXEC_MARKER));
    assert!(!KILLER.contains("abc"));
}
