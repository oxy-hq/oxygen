//! `IsolationAgentExecutor`: runs one `isolation_agent` `TaskSpec::Custom`.
//!
//! Fail closed, in this order, each before anything starts: the flag is on for
//! the org, the proxy is configured, the workspace has a model key. Only then
//! is a token minted and an environment acquired with the network intent
//! `Platform([ModelProxy])` and nothing weaker; a grant that does not honour
//! it ends the run. The token goes to the guest on stdin and is revoked in the
//! shared store when the run ends, however it ends (a worker that dies first
//! leaves the token to its expiry).

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use chrono::Utc;
use futures::future::FutureExt;
use oxy_api_admin::isolation_agent::IsolationAgentTask;
use oxy_isolation::{
    AcquireRequest, Capabilities, Command, ExitStatus, IsolatedEnv, Isolation, IsolationError,
    Kill, Level, Network, Owner, PlatformEndpoint, Profile, Resources,
};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope, ISOLATION_AGENT};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::ISOLATION_AGENT_KIND;
use super::credential::ModelCredentials;
use super::service::{ModelProxy, ProxySource};
use crate::isolation_reports::RunReports;
use crate::isolation_run_tokens::{self, RunScope};

/// How long the environment may live: the backend ends it after this even if
/// the worker dies. The token expires with it.
const ENV_TTL: Duration = Duration::from_secs(15 * 60);
/// What the CLI's stdout may keep, and what stderr's tail may keep.
const STDOUT_CAP: usize = 64 * 1024;
const STDERR_TAIL: usize = 4 * 1024;
/// The answer kept on the run row.
const ANSWER_CAP: usize = 4 * 1024;
/// A run that found no environment (every sandbox in use, the quota full, the
/// backend's API away) goes back on the queue for this long, instead of
/// failing: a burst past the warm pools waits for one to free up.
const NO_ENV_RETRY: Duration = Duration::from_secs(30);
/// How long a run may keep waiting for an environment, across retries,
/// before the queue gives up on it (dead-letters it, which fails the run).
const NO_ENV_MAX_WAIT: Duration = Duration::from_secs(10 * 60);

/// Reads the token (first line of stdin) and the prompt (the rest), exports
/// the token for the CLI, and replaces itself with the CLI. The token is never
/// in argv or in the environment the backend was handed; the prompt is argv
/// inside the guest only. The CLI runs every tool without asking
/// (`bypassPermissions`): headless, an ask is a refusal, and the boundary is
/// the environment, its firewall and the proxy, not the CLI's prompts.
pub(super) const WRAPPER: &str = r#"set -eu
IFS= read -r OXY_TOKEN
ANTHROPIC_AUTH_TOKEN="$OXY_TOKEN"
export ANTHROPIC_AUTH_TOKEN
unset OXY_TOKEN
prompt="$(cat)"
if [ -n "${AGENT_MODEL:-}" ]; then
  exec claude -p "$prompt" --output-format json --permission-mode bypassPermissions --model "$AGENT_MODEL"
fi
exec claude -p "$prompt" --output-format json --permission-mode bypassPermissions
"#;

pub struct IsolationAgentExecutor {
    pub isolation: Arc<dyn Isolation>,
    pub flags: &'static dyn FeatureFlags,
    pub proxy: Arc<dyn ProxySource>,
    pub credentials: Arc<dyn ModelCredentials>,
    /// Where a run that reached a sandbox and failed keeps its report.
    pub reports: Arc<dyn RunReports>,
}

#[async_trait]
impl TaskExecutor for IsolationAgentExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let TaskSpec::Custom { kind, payload } = &assignment.spec else {
            return Err(format!(
                "unexpected spec for IsolationAgentExecutor: {:?}",
                assignment.spec
            ));
        };
        if kind != ISOLATION_AGENT_KIND {
            return Err(format!("unknown isolation agent kind: {kind}"));
        }
        let task: IsolationAgentTask = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad isolation agent payload: {e}"))?;
        task.validate()
            .map_err(|e| format!("bad isolation agent payload: {e}"))?;

        let (_events, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let cancel = CancellationToken::new();
        let run = Run {
            isolation: self.isolation.clone(),
            flags: self.flags,
            proxy: self.proxy.clone(),
            credentials: self.credentials.clone(),
            reports: self.reports.clone(),
            task,
            run_id: assignment.run_id,
            cancel: cancel.clone(),
        };
        agentic_core::hub_task::spawn_with_hub(async move {
            let _ = outcome_tx.send(run.outcome().await).await;
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

struct Run {
    isolation: Arc<dyn Isolation>,
    flags: &'static dyn FeatureFlags,
    proxy: Arc<dyn ProxySource>,
    credentials: Arc<dyn ModelCredentials>,
    reports: Arc<dyn RunReports>,
    task: IsolationAgentTask,
    run_id: String,
    cancel: CancellationToken,
}

/// What the CLI's process did.
struct Finished {
    exit: ExitStatus,
    stdout: Vec<u8>,
    stdout_bytes: u64,
    stderr_tail: Vec<u8>,
}

impl Run {
    /// Whatever happened, as a terminal outcome: a panic included.
    async fn outcome(self) -> TaskOutcome {
        let run_id = self.run_id.clone();
        let outcome = match AssertUnwindSafe(self.run()).catch_unwind().await {
            Ok(outcome) => outcome,
            Err(_) => {
                tracing::error!(%run_id, "isolation agent panicked");
                TaskOutcome::Failed("isolation agent panicked".to_string())
            }
        };
        self.revoke().await;
        outcome
    }

    /// End the run's token in the shared store: done, failed, cancelled or
    /// panicked all pass here. A store that cannot be reached leaves the token
    /// to its expiry (at most [`ENV_TTL`]).
    async fn revoke(&self) {
        let Ok(proxy) = self.proxy.proxy().await else {
            return;
        };
        if let Err(e) = proxy.tokens.revoke_run(&self.run_id, Utc::now()).await {
            tracing::warn!(run_id = %self.run_id, error = %e, "isolation agent: token not revoked, it expires on its own");
        }
    }

    async fn run(&self) -> TaskOutcome {
        let org = self.task.org_id;
        if !self.flags.enabled(ISOLATION_AGENT, FlagScope::Org(org)) {
            return TaskOutcome::Failed("isolation_agent is off for this org".to_string());
        }
        let proxy = match self.proxy.proxy().await {
            Ok(p) => p,
            Err(why) => return TaskOutcome::Failed(why),
        };
        let key = match self.credentials.credential(self.task.workspace_id).await {
            Ok(k) => k,
            Err(why) => return TaskOutcome::Failed(format!("no model credential: {why}")),
        };
        let scope = RunScope {
            run_id: self.run_id.clone(),
            org_id: org,
            workspace_id: self.task.workspace_id,
        };
        // The key is not kept: the proxy resolves it per call for the
        // workspace the token's row names.
        drop(key);
        let ttl = chrono::Duration::from_std(ENV_TTL).unwrap_or(chrono::Duration::minutes(15));
        let token = match isolation_run_tokens::mint(&*proxy.tokens, &scope, ttl, Utc::now()).await
        {
            Ok(token) => token,
            Err(why) => return TaskOutcome::Failed(format!("no run token: {why}")),
        };
        self.in_environment(&proxy, &token).await
    }

    async fn in_environment(&self, proxy: &ModelProxy, token: &str) -> TaskOutcome {
        let request = acquire_request(&self.task, &self.run_id);
        let started = Instant::now();
        let env = match self.isolation.acquire(request.clone()).await {
            Ok(env) => env,
            Err(e) if e.retryable() => return no_env_yet(&self.run_id, &e),
            Err(e) => return TaskOutcome::Failed(acquire_failure(&e)),
        };
        let acquire_ms = ms(started.elapsed());
        let (env_id, grant) = (env.id().to_string(), env.grant().clone());
        let ran = match grant.satisfies(&request) {
            Ok(()) => self.exec_cli(&*env, &grant.scratch_dir, proxy, token).await,
            Err(why) => Err(Some(IsolationError::Backend(format!(
                "the grant does not honour the request: {why}"
            )))),
        };
        let released = Instant::now();
        let release = env.release().await;
        if let Err(e) = &release {
            tracing::warn!(run_id = %self.run_id, %env_id, error = %e, "isolation agent: release failed");
        }
        let release_ms = ms(released.elapsed());
        let model_calls = match proxy.tokens.tally(&self.run_id).await {
            Ok(tally) => tally.to_json(),
            Err(e) => json!({ "error": format!("the run's tally could not be read: {e}") }),
        };
        let report = Report {
            backend: self.isolation.backend().name,
            env_id,
            acquire_ms,
            release_ms,
            release_error: release.err().map(|e| e.to_string()),
            model_calls,
        };
        let (outcome, failed_report) = match ran {
            Err(None) => (TaskOutcome::Cancelled, None),
            Err(Some(e)) => (
                TaskOutcome::Failed(format!("{e} (retryable: {})", e.retryable())),
                Some(broke_report(&report, &e)),
            ),
            Ok(done) => finish(done, report),
        };
        if let Some(report) = failed_report {
            self.reports.record_failed(&self.run_id, report).await;
        }
        outcome
    }

    /// Start the CLI, feed it the token and the prompt, drain its output.
    /// `Err(None)` is a cancel.
    async fn exec_cli(
        &self,
        env: &dyn IsolatedEnv,
        scratch: &Option<String>,
        proxy: &ModelProxy,
        token: &str,
    ) -> Result<Finished, Option<IsolationError>> {
        let timeout = Duration::from_secs(self.task.timeout_secs as u64);
        let mut command = Command::new(["bash", "-c", WRAPPER, "oxy-agent"], timeout)
            .env("ANTHROPIC_BASE_URL", proxy.base_url.clone())
            .env("DISABLE_TELEMETRY", "1")
            .env("DISABLE_AUTOUPDATER", "1")
            .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
        if let Some(dir) = scratch {
            command = command.env("HOME", dir.clone());
        }
        if let Some(model) = &self.task.model {
            command = command.env("AGENT_MODEL", model.clone());
        }
        let process = env.exec(command).await.map_err(Some)?;
        let mut guard = KillOnDrop(Some(process.kill));
        let input = format!("{token}\n{}", self.task.prompt);
        let work = async {
            let mut stdin = process.stdin;
            let write = async move {
                // The CLI may exit before reading all of it: not an error.
                let _ = stdin.write_all(input.as_bytes()).await;
                let _ = stdin.shutdown().await;
            };
            let (_, (stdout, stdout_bytes), (stderr_tail, _), exit) = tokio::join!(
                write,
                read_head(process.stdout, STDOUT_CAP),
                read_tail(process.stderr, STDERR_TAIL),
                process.exit,
            );
            exit.map(|exit| Finished {
                exit,
                stdout,
                stdout_bytes,
                stderr_tail,
            })
        };
        let result = tokio::select! {
            r = work => r.map_err(Some),
            _ = self.cancel.cancelled() => Err(None),
        };
        if result.is_ok() {
            guard.0 = None;
        }
        result
    }
}

/// Kills the command it holds when dropped still holding it.
struct KillOnDrop(Option<Kill>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(kill) = self.0.take() {
            kill.kill();
        }
    }
}

/// The first `cap` bytes of a stream and its full length; the rest is read
/// and dropped so the guest never blocks on a full pipe.
async fn read_head(mut r: impl AsyncRead + Unpin, cap: usize) -> (Vec<u8>, u64) {
    let (mut kept, mut total) = (Vec::new(), 0u64);
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        total += n as u64;
        let room = cap.saturating_sub(kept.len());
        kept.extend_from_slice(&buf[..n.min(room)]);
    }
    (kept, total)
}

/// The last `cap` bytes of a stream.
async fn read_tail(mut r: impl AsyncRead + Unpin, cap: usize) -> (Vec<u8>, u64) {
    let (mut kept, mut total) = (Vec::<u8>::new(), 0u64);
    let mut buf = vec![0u8; 16 * 1024];
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        total += n as u64;
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > cap * 2 {
            kept.drain(..kept.len() - cap);
        }
    }
    if kept.len() > cap {
        kept.drain(..kept.len() - cap);
    }
    (kept, total)
}

/// What the run asks the port for: a small agent environment whose only way
/// out is the model proxy.
pub(super) fn acquire_request(task: &IsolationAgentTask, run_id: &str) -> AcquireRequest {
    AcquireRequest {
        profile: Profile::new(Profile::AGENT_CODE),
        resources: Resources {
            cpu_millis: 1000,
            memory_mib: 1024,
            scratch_mib: 256,
        },
        network: Network::Platform(vec![PlatformEndpoint::ModelProxy]),
        ttl: ENV_TTL,
        owner: Owner::Workspace {
            org: task.org_id,
            workspace: task.workspace_id,
        },
        min_level: Level::MicroVm,
        purpose: format!("{ISOLATION_AGENT_KIND}:{run_id}"),
        idle_timeout: None,
        needs: Capabilities::NONE,
    }
}

/// Hand the run back to the queue: nothing ran, nothing is recorded on the
/// run, and its token is revoked on the way out like any other ending (the
/// next claim mints another).
fn no_env_yet(run_id: &str, error: &IsolationError) -> TaskOutcome {
    tracing::info!(%run_id, %error, "isolation agent: no environment yet, retrying later");
    TaskOutcome::Deferred {
        delay_secs: NO_ENV_RETRY.as_secs(),
        max_wait_secs: NO_ENV_MAX_WAIT.as_secs(),
        reason: format!("no isolated environment yet: {error}"),
    }
}

fn acquire_failure(error: &IsolationError) -> String {
    format!(
        "could not acquire an isolated environment: {error} (not retryable: the same request \
         fails the same way)"
    )
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

struct Report {
    backend: &'static str,
    env_id: String,
    acquire_ms: f64,
    release_ms: f64,
    release_error: Option<String>,
    model_calls: Value,
}

fn exit_json(exit: ExitStatus) -> Value {
    match exit {
        ExitStatus::Exited(code) => json!({ "kind": "exited", "code": code }),
        ExitStatus::Killed { signal } => json!({ "kind": "killed", "signal": signal }),
        ExitStatus::TimedOut => json!({ "kind": "timed_out" }),
    }
}

/// The CLI's `--output-format json` result text, or the raw output.
fn answer_of(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    let result = serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|v| v.get("result").and_then(Value::as_str).map(str::to_string));
    let answer = result.unwrap_or_else(|| text.trim().to_string());
    answer.chars().take(ANSWER_CAP).collect()
}

/// What a run that broke in its sandbox (an exec or grant error, no exit)
/// keeps: the sandbox, its timings and calls, and the error.
fn broke_report(report: &Report, error: &IsolationError) -> Value {
    json!({
        "backend": report.backend,
        "env_id": report.env_id,
        "acquire_ms": report.acquire_ms,
        "release_ms": report.release_ms,
        "release_error": report.release_error,
        "model_calls": report.model_calls,
        "error": error.to_string(),
    })
}

/// The run's outcome, and, when it failed, the report to keep for it
/// ([`RunReports`]): a `Done` carries its own.
fn finish(done: Finished, report: Report) -> (TaskOutcome, Option<Value>) {
    let stderr = String::from_utf8_lossy(&done.stderr_tail).into_owned();
    let metadata = json!({
        "backend": report.backend,
        "env_id": report.env_id,
        "acquire_ms": report.acquire_ms,
        "release_ms": report.release_ms,
        "release_error": report.release_error,
        "exit": exit_json(done.exit),
        "stdout_bytes": done.stdout_bytes,
        "stdout": String::from_utf8_lossy(&done.stdout),
        "stderr_tail": stderr,
        "model_calls": report.model_calls,
    });
    if done.exit.success() {
        let outcome = TaskOutcome::Done {
            answer: answer_of(&done.stdout),
            metadata: Some(metadata),
        };
        return (outcome, None);
    }
    let tail: Vec<char> = stderr.chars().collect();
    let tail: String = tail[tail.len().saturating_sub(500)..].iter().collect();
    let outcome = TaskOutcome::Failed(format!(
        "the agent did not exit 0 ({}) in {} after {}: {tail}",
        exit_json(done.exit),
        report.env_id,
        report.model_calls
    ));
    (outcome, Some(metadata))
}
