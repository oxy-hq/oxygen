//! What one command becomes on the wire, and what its answer is parsed back
//! into.
//!
//! `executeCommand` runs a string under a pseudo-terminal (`\r\n` line ends)
//! and reports one merged stream: all output in `stdout` on exit 0, in
//! `stderr` otherwise (measured 2026-12-17). It has no stdin and no argv. So
//! the port's command is run by a small script that
//!
//! 1. decodes staged stdin (base64, written with `writeFiles`) into a file,
//! 2. runs the command with its own environment, stdin from that file, stdout
//!    and stderr into two files, under `timeout -s KILL`,
//! 3. prints the exit code and both files base64-encoded, on three lines.
//!
//! That gives separate, binary-safe streams and the real exit code. It is
//! The runner also drops `AWS_CA_BUNDLE`, the one `AWS_*` variable the guest
//! sets: it is the path of the system CA bundle (the default anyway), not a
//! credential, and the port's rule is that no `AWS_*` variable is visible.
//!
//! That is why [`oxy_isolation::Capabilities::stream_stdin`] is `false`: the command
//! starts once its whole input is staged, and its output arrives when it ends.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use oxy_isolation::{Command, ExitStatus, IsolationError, Refused};

/// The variable naming one exec in the guest, so a kill finds the command and
/// what it started. The same marker the Kubernetes backend uses.
pub const EXEC_MARKER: &str = "ISOLATION_EXEC_ID";
/// Where staged stdin lands, relative to the session's working directory
/// (`writeFiles` takes relative paths only).
pub const STAGE_DIR: &str = ".oxy-in";
/// How long past the command's timeout the in-guest `timeout` waits: the
/// client deadline fires first and kills by marker; this is the backstop.
const IN_GUEST_GRACE_SECS: u64 = 5;

const TAG: &str = "OXY1";

/// The runner. Positional arguments: exec id, timeout seconds, staged (0/1),
/// number of `K=V` pairs, those pairs, then argv.
const RUNNER: &str = r#"id=$1; secs=$2; staged=$3; nenv=$4; shift 4
d=/tmp/.oxy-$id; mkdir -p "$d" /tmp/scratch || exit 125
envs=(); i=0; while [ "$i" -lt "$nenv" ]; do envs+=("$1"); shift; i=$((i+1)); done
if [ "$staged" = 1 ]; then base64 -d < ".oxy-in/$id.b64" > "$d/in"; rm -f ".oxy-in/$id.b64"; else : > "$d/in"; fi
env -u AWS_CA_BUNDLE ISOLATION_EXEC_ID="$id" "${envs[@]}" timeout -s KILL "$secs" "$@" < "$d/in" > "$d/out" 2> "$d/err"
rc=$?
printf 'OXY1 rc=%s\n' "$rc"
printf 'OXY1 out='; base64 -w0 < "$d/out"; printf '\n'
printf 'OXY1 err='; base64 -w0 < "$d/err"; printf '\n'
rm -rf "$d""#;

/// Kills every process whose environment holds the marker `$1`. Twice, to
/// catch a fork between the scan and the kill; `$1` is an argument, so the
/// killer's own environment does not hold it.
const KILLER: &str = r#"for round in 1 2; do for p in /proc/[0-9]*; do tr '\0' '\n' < "$p/environ" 2>/dev/null | grep -qx "ISOLATION_EXEC_ID=$1" && kill -KILL "${p#/proc/}"; done; done"#;

/// `'…'` with embedded single quotes closed, escaped and reopened.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The command string that runs `command` under `exec_id`; `staged` when its
/// stdin was written first.
pub fn run_script(
    command: &Command,
    exec_id: &str,
    staged: bool,
) -> Result<String, IsolationError> {
    command.validate()?;
    let refuse = |why: String| IsolationError::refused(Refused::Request, why);
    let program = &command.argv[0];
    if program.starts_with('-') || program.contains('=') {
        return Err(refuse(format!("{program:?} is not a program name")));
    }
    if command.env.iter().any(|(k, _)| k == EXEC_MARKER) {
        return Err(refuse(format!("{EXEC_MARKER} is reserved")));
    }
    let secs = command.timeout.as_secs() + u64::from(command.timeout.subsec_nanos() > 0);
    let mut parts = vec![
        "bash".to_string(),
        "-c".to_string(),
        quote(RUNNER),
        "oxy".to_string(),
        exec_id.to_string(),
        (secs + IN_GUEST_GRACE_SECS).to_string(),
        u8::from(staged).to_string(),
        command.env.len().to_string(),
    ];
    parts.extend(command.env.iter().map(|(k, v)| quote(&format!("{k}={v}"))));
    parts.extend(command.argv.iter().map(|a| quote(a)));
    Ok(parts.join(" "))
}

/// The command string that kills `exec_id`'s processes.
pub fn kill_script(exec_id: &str) -> String {
    format!("bash -c {} oxy {}", quote(KILLER), quote(exec_id))
}

/// What the runner printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Parse the runner's three lines out of a tool answer (its `stdout` or its
/// `stderr`, whichever the service put them in).
pub fn parse(output: &str) -> Result<Ran, IsolationError> {
    let field = |name: &str| {
        output.lines().find_map(|line| {
            line.trim_end_matches('\r')
                .strip_prefix(TAG)
                .and_then(|rest| rest.trim_start().strip_prefix(name))
        })
    };
    let malformed = |what: &str| {
        IsolationError::Backend(format!(
            "the command runner's answer had no {what}: {}",
            tail(output)
        ))
    };
    let rc = field("rc=")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .ok_or_else(|| malformed("exit code"))?;
    let decode = |name: &str| {
        let text = field(name).ok_or_else(|| malformed(name))?;
        STANDARD
            .decode(text.trim())
            .map_err(|e| IsolationError::Backend(format!("bad output encoding: {e}")))
    };
    Ok(Ran {
        status: ExitStatus::Exited(rc),
        stdout: decode("out=")?,
        stderr: decode("err=")?,
    })
}

fn tail(s: &str) -> String {
    let t: String = s
        .chars()
        .rev()
        .take(300)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    t.replace(['\r', '\n'], " ")
}

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
