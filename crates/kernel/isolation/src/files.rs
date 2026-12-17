//! Files in and out of an environment: the default `put_file`, `get_file` and
//! `list` of [`crate::IsolatedEnv`], over exec and a POSIX shell, and the
//! rules every backend's own version keeps.
//!
//! **Off the hot path.** Disk writes inside a Nitro microVM run at about
//! 3 MB/s, so a file lives in the environment's scratch, which a microVM
//! backend keeps in memory, and a big input is better streamed to the program
//! over stdin than written first. These are for result sets in and charts or
//! exports out, capped at [`MAX_FILE_BYTES`].
//!
//! **Inside scratch only.** A path must be absolute and under the grant's
//! `scratch_dir`, with no `..` and no NUL; anything else is refused before a
//! command runs. What a program hands back goes under [`OUTPUT_DIR`] in
//! scratch, which it finds as `$OXY_OUTPUT_DIR` when its caller sets it.

use std::time::Duration;

use crate::IsolatedEnv;
use crate::error::{IsolationError, Refused};
use crate::grant::Grant;
use crate::io::{collect, collect_holding_stdin};
use crate::process::Command;

/// The largest file `put_file` takes or `get_file` returns: 64 MiB. A bigger
/// one belongs in object storage, read by the program itself.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The directory under scratch where a program leaves what its caller
/// collects (charts, exports): `<scratch_dir>/out`.
pub const OUTPUT_DIR: &str = "out";

/// How long one file operation may take.
const FILE_OP_TIMEOUT: Duration = Duration::from_secs(120);

/// The exit code the `get_file` script uses for "larger than the cap".
const TOO_LARGE: i32 = 3;
/// The exit code the scripts use for "no such file or directory".
const MISSING: i32 = 4;

/// One entry of a directory, as [`crate::IsolatedEnv::list`] returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// The name within the directory, not the path.
    pub name: String,
    /// Bytes, for a file; 0 for a directory.
    pub size: u64,
    pub is_dir: bool,
}

impl Grant {
    /// `<scratch_dir>/out`, when the environment has scratch.
    pub fn output_dir(&self) -> Option<String> {
        self.scratch_dir
            .as_ref()
            .map(|dir| format!("{}/{OUTPUT_DIR}", dir.trim_end_matches('/')))
    }
}

/// `path` if it names something inside the grant's scratch, else a refusal.
pub fn check_path<'a>(grant: &Grant, path: &'a str) -> Result<&'a str, IsolationError> {
    let Some(scratch) = grant.scratch_dir.as_deref() else {
        return Err(IsolationError::refused(
            Refused::Request,
            "the environment has no scratch, so no files",
        ));
    };
    let scratch = scratch.trim_end_matches('/');
    let inside = path
        .strip_prefix(scratch)
        .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1);
    let clean = !path.contains('\0') && !path.split('/').any(|part| part == "..");
    if !(inside && clean) {
        return Err(IsolationError::refused(
            Refused::Request,
            format!("{path:?} is not a path inside the scratch directory {scratch:?}"),
        ));
    }
    Ok(path)
}

/// The default `put_file`: exactly `bytes.len()` bytes over stdin, creating
/// parent directories, and an error unless that many landed. The program
/// reads a length rather than to end of input, and stdin stays open until it
/// exits ([`collect_holding_stdin`]): over Kubernetes exec, end of input can
/// arrive before the last of the input does.
pub async fn put_file_over_exec<E: IsolatedEnv + ?Sized>(
    env: &E,
    path: &str,
    bytes: &[u8],
) -> Result<(), IsolationError> {
    let path = check_path(env.grant(), path)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(IsolationError::refused(
            Refused::Limit,
            format!(
                "{} bytes is over the {MAX_FILE_BYTES}-byte file cap",
                bytes.len()
            ),
        ));
    }
    let script = r#"mkdir -p "$(dirname "$1")" || exit 1
head -c "$2" > "$1" || exit 1
n=$(wc -c < "$1") || exit 1
[ $n -eq "$2" ] || { echo "received $n of $2 bytes" >&2; exit 1; }"#;
    let len = bytes.len().to_string();
    let command = Command::new(["sh", "-c", script, "sh", path, &len], FILE_OP_TIMEOUT);
    let process = env.exec(command).await?;
    let done = collect_holding_stdin(process, bytes, 0).await?;
    if !done.status.success() {
        return Err(failed("put_file", path, &done.stderr, done.status));
    }
    Ok(())
}

/// The default `get_file`: refused past `max_bytes` (itself capped at
/// [`MAX_FILE_BYTES`]) without reading the file.
pub async fn get_file_over_exec<E: IsolatedEnv + ?Sized>(
    env: &E,
    path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, IsolationError> {
    let path = check_path(env.grant(), path)?;
    let cap = max_bytes.min(MAX_FILE_BYTES);
    let script = format!(
        r#"[ -f "$1" ] || exit {MISSING}; n=$(wc -c < "$1") || exit 1; [ "$n" -le "$2" ] || exit {TOO_LARGE}; exec cat "$1""#
    );
    let command = Command::new(
        ["sh", "-c", script.as_str(), "sh", path, &cap.to_string()],
        FILE_OP_TIMEOUT,
    );
    let process = env.exec(command).await?;
    // One byte past the cap tells a file that grew between `wc` and `cat`.
    let done = collect(process, b"", cap as usize + 1).await?;
    match done.status.code() {
        Some(0) if !done.stdout_truncated && done.stdout.len() as u64 <= cap => Ok(done.stdout),
        Some(0) | Some(TOO_LARGE) => Err(IsolationError::refused(
            Refused::Limit,
            format!("{path:?} is larger than {cap} bytes"),
        )),
        Some(MISSING) => Err(IsolationError::NotFound(path.to_string())),
        _ => Err(failed("get_file", path, &done.stderr, done.status)),
    }
}

/// The default `list`: the entries of one directory, not recursive, hidden
/// names included. A name holding a tab or a newline is left out.
pub async fn list_over_exec<E: IsolatedEnv + ?Sized>(
    env: &E,
    dir: &str,
) -> Result<Vec<FileEntry>, IsolationError> {
    let dir = check_path(env.grant(), dir)?;
    let script = format!(
        r#"[ -d "$1" ] || exit {MISSING}
for f in "$1"/* "$1"/.[!.]* "$1"/..?*; do
  [ -e "$f" ] || [ -L "$f" ] || continue
  n=${{f##*/}}
  if [ -d "$f" ]; then printf 'd\t0\t%s\n' "$n"
  else printf 'f\t%s\t%s\n' "$(wc -c < "$f" | tr -d ' ')" "$n"; fi
done"#
    );
    let command = Command::new(["sh", "-c", script.as_str(), "sh", dir], FILE_OP_TIMEOUT);
    let process = env.exec(command).await?;
    let done = collect(process, b"", 4 * 1024 * 1024).await?;
    match done.status.code() {
        Some(0) => Ok(parse_listing(&done.stdout)),
        Some(MISSING) => Err(IsolationError::NotFound(dir.to_string())),
        _ => Err(failed("list", dir, &done.stderr, done.status)),
    }
}

/// The `list` script's output: `d|f <tab> size <tab> name` per line.
pub(crate) fn parse_listing(out: &[u8]) -> Vec<FileEntry> {
    let text = String::from_utf8_lossy(out);
    let mut entries: Vec<FileEntry> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let kind = parts.next()?;
            let size = parts.next()?.parse().ok()?;
            let name = parts.next()?;
            (!name.is_empty()).then(|| FileEntry {
                name: name.to_string(),
                size,
                is_dir: kind == "d",
            })
        })
        .collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

fn failed(op: &str, path: &str, stderr: &[u8], status: crate::ExitStatus) -> IsolationError {
    IsolationError::Backend(format!(
        "{op} {path:?} ended {status:?}: {}",
        String::from_utf8_lossy(stderr).trim()
    ))
}
