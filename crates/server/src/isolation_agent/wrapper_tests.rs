//! The wrapper the guest runs, run here under bash with a stand-in `claude`
//! that prints the arguments it was given, one per line.

use std::io::Write;
use std::process::{Command, Stdio};

use super::executor::WRAPPER;

/// What `claude` was called with, when the wrapper runs with `stdin` and,
/// if given, `AGENT_MODEL` set.
fn claude_args(stdin: &str, model: Option<&str>) -> Vec<String> {
    let bin = tempfile::tempdir().expect("a temp dir");
    let fake = bin.path().join("claude");
    std::fs::write(
        &fake,
        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done\n",
    )
    .expect("the stand-in claude");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
            .expect("make it executable");
    }
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = Command::new("bash");
    cmd.args(["-c", WRAPPER, "oxy-agent"])
        .env_clear()
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(model) = model {
        cmd.env("AGENT_MODEL", model);
    }
    let mut child = cmd.spawn().expect("bash runs");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("the wrapper exits");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .lines()
        .map(str::to_string)
        .collect()
}

/// The microVM, its firewall and the model proxy are the boundary, so the CLI
/// runs its tools without asking: headless, an ask is a refusal, and a run
/// that may only read is not the agent the task promises.
fn assert_bypasses(args: &[String]) {
    let at = args
        .iter()
        .position(|a| a == "--permission-mode")
        .unwrap_or_else(|| panic!("no --permission-mode in {args:?}"));
    assert_eq!(
        args.get(at + 1).map(String::as_str),
        Some("bypassPermissions")
    );
}

#[test]
fn the_cli_runs_its_tools_without_asking() {
    let args = claude_args("oxrun_token\nsay hi", None);
    assert_eq!(&args[..2], ["-p", "say hi"]);
    assert_bypasses(&args);
}

#[test]
fn the_cli_runs_its_tools_without_asking_when_a_model_is_named() {
    let args = claude_args("oxrun_token\nsay hi", Some("claude-x"));
    assert_bypasses(&args);
    let at = args.iter().position(|a| a == "--model").expect("--model");
    assert_eq!(args[at + 1], "claude-x");
}

#[test]
fn the_token_is_not_an_argument() {
    let args = claude_args("oxrun_token\nsay hi", Some("claude-x"));
    assert!(args.iter().all(|a| !a.contains("oxrun_token")), "{args:?}");
}
