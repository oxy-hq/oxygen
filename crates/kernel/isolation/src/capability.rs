//! What a backend can do beyond the core (acquire, exec, files, release):
//! [`Capabilities`], and the [`Language`]s of `run_code`.
//!
//! A caller names what it needs on the request ([`crate::AcquireRequest::needs`]);
//! a backend that lacks any of it refuses the acquire with
//! [`crate::Refused::Capability`], so a missing capability is found at acquire,
//! never halfway through the work.

use std::fmt;

/// Optional powers, each `true` when the backend has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// A running command's stdin is a live stream: the caller can write after
    /// reading, for as long as the command runs. What frames between a worker
    /// and its parent (decision runs, Airway, the function worker) need. A
    /// backend without it takes the whole stdin before the command starts.
    pub stream_stdin: bool,
    /// [`crate::Isolation::attach`] works, from any process with the same
    /// backend: a chat thread's environment outlives one request and one pod.
    pub reattach: bool,
    /// [`crate::IsolatedEnv::run_code`] keeps an interpreter's state between
    /// calls, for every [`Language`] in [`Language::ALL`].
    pub run_code: bool,
}

impl Capabilities {
    /// Nothing beyond the core.
    pub const NONE: Capabilities = Capabilities {
        stream_stdin: false,
        reattach: false,
        run_code: false,
    };

    /// Whether `self` has everything `needed` has. On a miss, the first
    /// missing capability's name.
    pub fn covers(&self, needed: &Capabilities) -> Result<(), &'static str> {
        let missing = [
            (needed.stream_stdin && !self.stream_stdin, "stream_stdin"),
            (needed.reattach && !self.reattach, "reattach"),
            (needed.run_code && !self.run_code, "run_code"),
        ];
        match missing.iter().find(|(miss, _)| *miss) {
            Some((_, name)) => Err(name),
            None => Ok(()),
        }
    }
}

/// A language `run_code` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Python,
}

impl Language {
    pub const ALL: [Language; 1] = [Language::Python];
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Language::Python => "python",
        })
    }
}

/// What one `run_code` call left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRun {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Whether the code raised. The interpreter, and its state, live on.
    pub raised: bool,
}
