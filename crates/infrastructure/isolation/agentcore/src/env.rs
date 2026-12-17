//! One acquired environment: a session, and the commands running in it.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use oxy_isolation::files::check_path;
use oxy_isolation::{
    CodeRun, Command, ExitStatus, Grant, IsolatedEnv, IsolatedProcess, IsolationError, Kill,
    Language, MAX_FILE_BYTES, Refused,
};
use tokio::io::{AsyncWriteExt, DuplexStream};
use tokio::sync::{oneshot, watch};

use crate::plane::PlaneError;
use crate::run::{Finished, Session, plane_error};
use crate::stdin::StdinBuf;

/// Pipe buffer per output stream between the task and the caller.
const PIPE_BUF: usize = 64 * 1024;
/// How long one file operation may take.
const FILE_OP_TIMEOUT: Duration = Duration::from_secs(120);

pub struct AgentCoreEnv {
    pub(crate) id: String,
    pub(crate) grant: Grant,
    pub(crate) session: Arc<Session>,
    /// Acquired re-attachable: a dropped handle leaves the session for
    /// release or its timeout.
    pub(crate) reattachable: bool,
    /// The session is known stopped: nothing for `Drop` to do.
    pub(crate) stopped: bool,
}

#[async_trait]
impl IsolatedEnv for AgentCoreEnv {
    fn id(&self) -> &str {
        &self.id
    }

    fn grant(&self) -> &Grant {
        &self.grant
    }

    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError> {
        self.check_live()?;
        check_command(&command)?;
        let (stdin, stdin_rx) = StdinBuf::new();
        let (out_w, out_r) = tokio::io::duplex(PIPE_BUF);
        let (err_w, err_r) = tokio::io::duplex(PIPE_BUF);
        let (exit_tx, exit_rx) = oneshot::channel();
        let (kill_tx, kill_rx) = watch::channel(false);
        let session = Arc::clone(&self.session);
        tokio::spawn(async move {
            let mut kill_rx = kill_rx;
            let done = match session.input(stdin_rx, &mut kill_rx).await {
                Ok(input) => session.execute(&command, &input, kill_rx).await,
                Err(status) => Ok(Finished {
                    status,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                }),
            };
            deliver(done, exit_tx, out_w, err_w).await;
        });
        Ok(IsolatedProcess {
            stdin: Box::pin(stdin),
            stdout: Box::pin(out_r),
            stderr: Box::pin(err_r),
            exit: async move {
                exit_rx.await.unwrap_or_else(|_| {
                    Err(IsolationError::Gone("the command's task ended".into()))
                })
            }
            .boxed(),
            kill: Kill::new(move || {
                kill_tx.send_replace(true);
            }),
        })
    }

    /// Over one `executeCommand` with the bytes as its stdin: the default
    /// holds stdin open until the command exits, which a backend that takes
    /// its whole input first cannot serve.
    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), IsolationError> {
        self.check_live()?;
        let path = check_path(&self.grant, path)?;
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
cat > "$1" || exit 1
n=$(wc -c < "$1") || exit 1
[ "$n" -eq "$2" ] || { echo "received $n of $2 bytes" >&2; exit 1; }"#;
        let len = bytes.len().to_string();
        let command = Command::new(["sh", "-c", script, "sh", path, &len], FILE_OP_TIMEOUT);
        let done = self.run_collect(&command, bytes).await?;
        if !done.status.success() {
            return Err(IsolationError::Backend(format!(
                "put_file {path:?} ended {:?}: {}",
                done.status,
                String::from_utf8_lossy(&done.stderr).trim()
            )));
        }
        Ok(())
    }

    async fn run_code(
        &self,
        language: Language,
        code: &str,
        timeout: Duration,
    ) -> Result<CodeRun, IsolationError> {
        self.check_live()?;
        let Language::Python = language;
        let call = self
            .session
            .plane
            .code(&self.session.interpreter, &self.session.id, code);
        let out = match tokio::time::timeout(timeout, call).await {
            Ok(result) => result.map_err(plane_error)?,
            Err(_) => {
                return Err(IsolationError::Backend(format!(
                    "run_code did not finish within {timeout:?}"
                )));
            }
        };
        Ok(CodeRun {
            raised: out.is_error || out.exit_code.is_some_and(|c| c != 0),
            stdout: out.stdout.into_bytes(),
            stderr: out.stderr.into_bytes(),
        })
    }

    async fn release(mut self: Box<Self>) -> Result<(), IsolationError> {
        self.session.released.send_replace(true);
        self.stopped = true;
        match self
            .session
            .plane
            .stop(&self.session.interpreter, &self.session.id)
            .await
        {
            // Already ended by its timeout, or never there: release is idempotent.
            Ok(()) | Err(PlaneError::NotFound(_)) => Ok(()),
            Err(e) => Err(plane_error(e)),
        }
    }
}

impl AgentCoreEnv {
    fn check_live(&self) -> Result<(), IsolationError> {
        if *self.session.released.borrow() {
            return Err(IsolationError::Gone(format!("{} was released", self.id)));
        }
        Ok(())
    }

    /// Run `command` with all of `stdin`, to its end.
    async fn run_collect(
        &self,
        command: &Command,
        stdin: &[u8],
    ) -> Result<Finished, IsolationError> {
        check_command(command)?;
        let (_keep, kill) = watch::channel(false);
        self.session.execute(command, stdin, kill).await
    }
}

/// A command the port accepts at all; the service's request limit is handled
/// by running a long one as a task.
fn check_command(command: &Command) -> Result<(), IsolationError> {
    command.validate()
}

/// Resolve `exit` first (a caller may await it before reading), then write
/// the outputs for it to drain.
async fn deliver(
    done: Result<Finished, IsolationError>,
    exit: oneshot::Sender<Result<ExitStatus, IsolationError>>,
    mut out: DuplexStream,
    mut err: DuplexStream,
) {
    let (status, stdout, stderr) = match done {
        Ok(f) => (Ok(f.status), f.stdout, f.stderr),
        Err(e) => (Err(e), Vec::new(), Vec::new()),
    };
    let _ = exit.send(status);
    // A caller that stopped reading closes the pipe; that is its business.
    let _ = out.write_all(&stdout).await;
    let _ = err.write_all(&stderr).await;
}

impl Drop for AgentCoreEnv {
    fn drop(&mut self) {
        if self.stopped {
            return;
        }
        if self.reattachable {
            tracing::debug!(session = %self.id, "a re-attachable environment's handle was dropped; leaving its session for release or its timeout");
            return;
        }
        self.session.released.send_replace(true);
        tracing::warn!(session = %self.id, "an isolated environment was dropped unreleased; stopping its session");
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(session = %self.id, "no runtime to stop the session on; its timeout will end it");
            return;
        };
        let session = Arc::clone(&self.session);
        handle.spawn(async move {
            if let Err(e) = session.plane.stop(&session.interpreter, &session.id).await {
                tracing::warn!(session = %session.id, error = %e, "stopping a dropped environment's session failed; its timeout will end it");
            }
        });
    }
}
