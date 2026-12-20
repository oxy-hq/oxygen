//! Step 4 of the sandbox design: one Airway run in an isolated environment
//! of its own, behind the per-org `airway_sandbox` flag
//! (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`, "1. Airway:
//! one sandbox per run").
//!
//! ```text
//! worker (this module)                         isolated environment (`airway` profile)
//! acquire(airway, PublicAnd[Airhouse], 1 or 3 GiB) ───▶ a claimed pod, warm
//! exec `oxy airway-runner` ──────────────────▶ the runner (`super::child`)
//! parent::serve over the exec's stdin/stdout ◀▶ frames (`super::wire`)
//! release ───────────────────────────────────▶ the claim is deleted; a pod is never reused
//! ```
//!
//! **No fallback.** Once the gate says isolated, the run happens in the
//! environment or not at all: a claim that cannot be had fails the run, and
//! says it can be retried; nothing here runs the engine in this process. A
//! fallback would run the work exactly where the flag meant to keep it out.
//!
//! **Released, always.** On the runner's outcome, on a failure to start it, on
//! cancel (after [`CANCEL_GRACE`] the command is killed), and on a grant that
//! does not honour the request. If the worker's task is dropped mid-run (its
//! process shutting down), dropping the environment releases it best effort
//! (the port's rule 4), and the backend's TTL is the backstop for a worker
//! that dies outright.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use oxy_isolation::{
    AcquireRequest, Capabilities, Command, ExitStatus, IsolatedEnv, IsolatedProcess, Isolation,
    IsolationError, Level, MAX_TTL, Network, Owner, PlatformEndpoint, Profile, Resources,
};
use sea_orm::DatabaseConnection;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::parent::{self, ParentPorts, RunnerOutcome};
use super::redact::Redactor;
use super::wire::{RunSettings, Secrets, Start};
use crate::ports::IsolatedRunGate;

/// The profile of an ordinary run: 1 GiB.
pub const PROFILE: &str = Profile::AIRWAY;
/// The profile of a run whose source kind is in [`LARGE_KINDS`]: 3 GiB. A
/// separate profile because a warm pool's pods are sized ahead of the claim;
/// the backend maps each profile to a pool whose requests equal its limits.
pub const LARGE_PROFILE: &str = "airway_large";
/// Source kinds that need [`LARGE_MEMORY_MIB`]: `sp_api` was OOM-killed at
/// 500 MiB and at 1 GiB on dev.
pub const LARGE_KINDS: &[&str] = &["sp_api"];
pub const MEMORY_MIB: u32 = 1024;
pub const LARGE_MEMORY_MIB: u32 = 3072;
const CPU_MILLIS: u32 = 1000;
/// Memory-backed scratch, the runner's `TMPDIR`: a source that stages a file
/// (a report, a download) writes it there.
const SCRATCH_MIB: u32 = 256;

/// How long a run waits for an environment before it fails, retryable. The
/// Kubernetes backend waits as long itself and deletes its claim on the way
/// out; this bound, a little longer, holds any backend to it without
/// abandoning a claim the backend is still waiting on.
pub const CLAIM_WAIT: Duration = Duration::from_secs(90);
const CLAIM_WAIT_MARGIN: Duration = Duration::from_secs(5);
/// How long a cancelled runner has to send `Done` before it is killed.
pub const CANCEL_GRACE: Duration = Duration::from_secs(30);
/// How long the runner has to exit once its stream ended, before it is killed.
const EXIT_GRACE: Duration = Duration::from_secs(30);
/// The runner's command timeout: inside the environment's TTL, so the
/// backend kills the command before it ends the environment under it.
const RUN_TIMEOUT: Duration = Duration::from_secs(MAX_TTL.as_secs() - 5 * 60);
/// The runner's stderr kept (a panic, the runtime's own messages); the run's
/// error carries the last [`STDERR_TAIL`] bytes of it, scrubbed.
const STDERR_CAP: usize = 64 * 1024;
const STDERR_TAIL: usize = 2 * 1024;

/// The program an environment of the `airway` profiles runs: the `oxy`
/// binary of the runner image, on its `PATH`.
pub const RUNNER_PROGRAM: &str = "oxy";

/// What a worker needs to run Airway isolated: the process's isolation port
/// and the gate that decides, per run, whether to. Installed once at boot by
/// `oxy-server` ([`install`]).
#[derive(Clone)]
pub struct IsolatedRuns {
    pub isolation: Arc<dyn Isolation>,
    pub gate: Arc<dyn IsolatedRunGate>,
}

static INSTALLED: OnceLock<IsolatedRuns> = OnceLock::new();

/// Install this process's [`IsolatedRuns`]. Called once at boot by
/// `oxy-server`, on every role, beside the egress list and the ambient-read
/// prefixes. The first call wins; the return says whether this was it.
///
/// A process that never installs reads the gate as off for every org: no
/// flag can be read there, as a per-org flag reads off for an org it cannot
/// read. It never decides "isolated" and then runs in process.
pub fn install(runs: IsolatedRuns) -> bool {
    INSTALLED.set(runs).is_ok()
}

/// The installed [`IsolatedRuns`], if any.
pub fn installed() -> Option<IsolatedRuns> {
    INSTALLED.get().cloned()
}

/// Where one run executes.
pub(crate) enum Placement {
    /// This process, as before the flag.
    InProcess,
    /// An isolated environment owned by `org`'s workspace.
    Isolated {
        isolation: Arc<dyn Isolation>,
        org: Uuid,
    },
    /// Neither: the gate could not tell, so the run fails, retryable.
    Unknown(String),
}

/// Ask the gate where `workspace_id`'s run executes.
pub(crate) async fn placement(
    runs: Option<&IsolatedRuns>,
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Placement {
    let Some(runs) = runs else {
        return Placement::InProcess;
    };
    match runs.gate.isolated_for(db, workspace_id).await {
        Ok(Some(org)) => Placement::Isolated {
            isolation: runs.isolation.clone(),
            org,
        },
        Ok(None) => Placement::InProcess,
        Err(why) => Placement::Unknown(format!(
            "could not tell whether this run belongs in an isolated environment \
             (`airway_sandbox`): {why}. The run failed and can be retried"
        )),
    }
}

/// Which run this is, for the acquire.
pub(crate) struct IsolatedRun<'a> {
    pub(crate) run_id: &'a str,
    pub(crate) org: Uuid,
    pub(crate) workspace_id: Uuid,
    pub(crate) source_kind: &'a str,
}

/// The acquire for `run`: the profile and memory its source kind needs, the
/// public internet plus the Airhouse wire endpoint and nothing else private,
/// the task lease's lifetime, a microVM, and stdin as a live stream (the
/// frames).
pub(crate) fn acquire_request(run: &IsolatedRun<'_>) -> AcquireRequest {
    let large = LARGE_KINDS.contains(&run.source_kind);
    let (profile, memory_mib) = if large {
        (LARGE_PROFILE, LARGE_MEMORY_MIB)
    } else {
        (PROFILE, MEMORY_MIB)
    };
    let mut purpose = format!("airway:{}", run.run_id);
    purpose.truncate(120);
    AcquireRequest {
        profile: Profile::new(profile),
        resources: Resources {
            cpu_millis: CPU_MILLIS,
            memory_mib,
            scratch_mib: SCRATCH_MIB,
        },
        network: Network::PublicAnd(vec![PlatformEndpoint::Airhouse]),
        ttl: MAX_TTL,
        idle_timeout: None,
        owner: Owner::Workspace {
            org: run.org,
            workspace: run.workspace_id,
        },
        min_level: Level::MicroVm,
        purpose,
        needs: Capabilities {
            stream_stdin: true,
            ..Capabilities::NONE
        },
    }
}

/// The settings this process would read from its own environment, for its
/// runner (`super::wire::RunSettings`): the run's admission, the workspace's
/// upload zone, the installed ambient-read prefixes and egress allowed hosts
/// as the operator wrote them, and the deployment tier `deployment` the
/// caller read from the `airway_deployment_config` row.
pub(crate) fn process_settings(
    admission: crate::AirwayAdmission,
    workspace_id: Uuid,
    deployment: crate::DeploymentValues,
) -> RunSettings {
    let (contract_policy, environment) = admission.to_strings();
    RunSettings {
        contract_policy: Some(contract_policy),
        environment: Some(environment),
        upload_zone_root: crate::upload_zone::workspace_zone_root(workspace_id).ok(),
        ambient_read_prefixes: crate::ambient_read::installed_prefixes(),
        egress_allow_hosts: crate::egress::installed_allow_hosts(),
        deployment,
        // `parent::serve` sets it from the ports it serves.
        dsn_provider: false,
    }
}

/// The values resolving a run's secrets put into its spec, by where they
/// sit: every string in `after`'s `source.config` (the spec once the executor
/// resolved its `*_var` references and its Google token) that `before`'s did
/// not hold at the same place, and the destination's resolved
/// `connection_string`; with the password of any that is a URL with one.
/// What an isolated runner scrubs from what it sends back (`Start::secrets`).
/// Only those two places: the resolvers write nowhere else, and scrubbing a
/// word like a destination's kind would mangle every message. For the same
/// reason a field in [`NOT_SECRET`] is not one, though resolution fills it;
/// only a password in its URL is.
pub fn resolved_secrets(before: &serde_json::Value, after: &serde_json::Value) -> Secrets {
    let mut secrets = std::collections::BTreeMap::new();
    for (path, pointer) in [
        ("source.config", "/source/config"),
        (
            "destination.config.connection_string",
            "/destination/config/connection_string",
        ),
    ] {
        if let Some(value) = after.pointer(pointer) {
            collect_added(
                path.to_string(),
                before.pointer(pointer),
                value,
                &mut secrets,
            );
        }
    }
    Secrets(secrets)
}

/// Fields resolution fills from a variable that are identifiers, not
/// credentials (the executor's `resolve_airway_source_secrets` table says so
/// of each): scrubbing `username: orders` would rewrite every table named
/// `orders`, and a `base_path` appears in descriptions, errors and
/// file-history keys as written.
const NOT_SECRET: &[&str] = &[
    "base_path",
    "username",
    "client_id",
    "realm_id",
    "account_id",
    "profile_id",
    "certificate_id",
];

fn collect_added(
    path: String,
    before: Option<&serde_json::Value>,
    after: &serde_json::Value,
    out: &mut std::collections::BTreeMap<String, String>,
) {
    use serde_json::Value;
    let child = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    match after {
        Value::String(value) if before != Some(after) => {
            if let Some(password) = url::Url::parse(value)
                .ok()
                .and_then(|u| u.password().map(str::to_string))
            {
                out.insert(format!("{path}.password"), password);
            }
            let field = path.rsplit('.').next().unwrap_or_default();
            if !NOT_SECRET.contains(&field) {
                out.insert(path, value.clone());
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                let was = before.and_then(|b| b.get(key));
                collect_added(child(key), was, value, out);
            }
        }
        Value::Array(items) => {
            for (i, value) in items.iter().enumerate() {
                let was = before.and_then(|b| b.get(i));
                collect_added(child(&i.to_string()), was, value, out);
            }
        }
        _ => {}
    }
}

/// Why a QuickBooks run with the flag on fails rather than runs. It does not
/// stay in process: that would run it exactly where the flag keeps an org's
/// runs out. Its token custody (`QuickBooksTokens`: a grant tolerates one
/// rotation writer) has no call frame yet, so the runner refuses it too.
pub const QUICKBOOKS_REFUSED: &str = "a `quickbooks` source cannot run in an isolated \
     environment yet (its token custody has no call to the worker), and with the \
     `airway_sandbox` flag on for this org it does not run in the worker's process either. \
     Turn `airway_sandbox` off for the org to run it";

/// Run `run` in an environment from `isolation`: acquire, build `start` (only
/// once there is somewhere to run it), exec the runner, serve its frames
/// from `ports`, release. Every failure is a failed outcome, never a run
/// anywhere else.
pub(crate) async fn run<F>(
    isolation: &dyn Isolation,
    run: IsolatedRun<'_>,
    start: F,
    ports: ParentPorts,
) -> RunnerOutcome
where
    F: Future<Output = Result<Start, String>>,
{
    if run.source_kind == "quickbooks" {
        return RunnerOutcome::failed(QUICKBOOKS_REFUSED, false);
    }
    let request = acquire_request(&run);
    let env = match acquire(isolation, &request).await {
        Ok(env) => env,
        Err(e) => return RunnerOutcome::failed(claim_failure(&e), false),
    };
    run_held(env, &request, start, ports).await
}

/// Run in `env`, already acquired for `request`: check its grant, build
/// `start`, exec the runner, serve its frames, release. The second half of
/// [`run`], and all of a run whose environment the executor acquired before
/// it started (`super::placement`).
pub(crate) async fn run_held<F>(
    env: Box<dyn IsolatedEnv>,
    request: &AcquireRequest,
    start: F,
    ports: ParentPorts,
) -> RunnerOutcome
where
    F: Future<Output = Result<Start, String>>,
{
    let outcome = match env.grant().satisfies(request) {
        Err(why) => RunnerOutcome::failed(
            format!("the isolated environment does not honour the request: {why}"),
            false,
        ),
        // Cancelled while waiting for the claim: nothing has started.
        Ok(()) if ports.cancel.is_cancelled() => {
            RunnerOutcome::failed("the run was cancelled before it started", false)
        }
        Ok(()) => match start.await {
            Ok(start) => run_in(env.as_ref(), start, ports).await,
            Err(why) => RunnerOutcome::failed(why, false),
        },
    };
    let id = env.id().to_string();
    if let Err(e) = env.release().await {
        tracing::warn!(env_id = %id, error = %e,
            "failed to release the airway run's isolated environment; its TTL ends it");
    }
    outcome
}

/// One worker run, as `AirwayWorker` hands it over once the gate said
/// isolated: the spec with this run's secrets resolved into it, and the
/// worker's own state store, credential provider and event channel, which
/// stay here and answer the runner's frames.
pub(crate) struct IsolatedPipeline {
    pub(crate) spec: crate::AirwayPipelineSpec,
    pub(crate) run_id: String,
    pub(crate) workspace_id: Uuid,
    pub(crate) org: Uuid,
    /// Read for the deployment tier the runner installs.
    pub(crate) db: Arc<DatabaseConnection>,
    pub(crate) state_store: Arc<dyn airway::state::StateStore>,
    pub(crate) credential_provider: Option<Arc<dyn crate::CredentialProvider>>,
    pub(crate) admission: crate::AirwayAdmission,
    /// This run's resolved secrets, which the runner scrubs from what it
    /// sends back.
    pub(crate) secrets: super::wire::Secrets,
    pub(crate) events: tokio::sync::mpsc::Sender<(String, serde_json::Value)>,
    pub(crate) cancel: CancellationToken,
    /// Set when a `pipeline_error` reached `events`, as the in-process
    /// forwarder sets it.
    pub(crate) saw_error: Arc<std::sync::atomic::AtomicBool>,
}

/// Where an isolated run gets its environment: acquired here, or held
/// already (the executor acquired it before the run started).
pub(crate) enum EnvSource {
    Acquire(Arc<dyn Isolation>),
    Held(Box<dyn IsolatedEnv>),
}

/// Run `pipeline` in an environment from `source`, with the result the
/// in-process path gives.
pub(crate) async fn run_pipeline(
    source: EnvSource,
    pipeline: IsolatedPipeline,
) -> Result<airway::destination::LoadInfo, crate::AirwayError> {
    let IsolatedPipeline {
        spec,
        run_id,
        workspace_id,
        org,
        db,
        state_store,
        credential_provider,
        admission,
        secrets,
        events,
        cancel,
        saw_error,
    } = pipeline;
    let source_kind = spec.source.kind.clone();
    let start = async move {
        let deployment = crate::deployment_config::load(&db)
            .await
            .map_err(|e| format!("read the airway deployment config: {e}"))?
            .unwrap_or_default();
        let spec = serde_json::to_value(&spec)
            .map_err(|e| format!("the run's spec does not serialize: {e}"))?;
        Ok(Start {
            protocol: super::wire::PROTOCOL_VERSION,
            spec,
            secrets,
            settings: process_settings(admission, workspace_id, deployment),
        })
    };
    // The environment cannot resolve the cluster's DNS: dial the address.
    let credential_provider = credential_provider
        .map(|p| Arc::new(super::pinned_host::PinnedHost(p)) as Arc<dyn crate::CredentialProvider>);
    let ports = ParentPorts {
        state_store,
        credential_provider,
        events,
        cancel,
    };
    let target = IsolatedRun {
        run_id: &run_id,
        org,
        workspace_id,
        source_kind: &source_kind,
    };
    let outcome = match source {
        EnvSource::Acquire(isolation) => run(isolation.as_ref(), target, start, ports).await,
        EnvSource::Held(env) => run_held(env, &acquire_request(&target), start, ports).await,
    };
    if outcome.reported_error {
        saw_error.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // The runner's own errors are `AirwayError`s already; one prefix is enough.
    outcome.result.map_err(|e| {
        crate::AirwayError::Other(e.strip_prefix("airway: ").unwrap_or(&e).to_string())
    })
}

/// Acquire, bounded by [`CLAIM_WAIT`]. Not abandoned on a cancel: a claim
/// the backend is still waiting on would outlive the run, so a cancel is
/// seen once the acquire answers, and that environment released.
pub(crate) async fn acquire(
    isolation: &dyn Isolation,
    request: &AcquireRequest,
) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
    match tokio::time::timeout(
        CLAIM_WAIT + CLAIM_WAIT_MARGIN,
        isolation.acquire(request.clone()),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(IsolationError::Capacity(format!(
            "none within {} s",
            CLAIM_WAIT.as_secs()
        ))),
    }
}

/// The run's error for an acquire that failed: retryable or not, and never a
/// run in this process instead.
pub(crate) fn claim_failure(e: &IsolationError) -> String {
    let not_here = "It did not run in the worker's process instead";
    match e {
        IsolationError::NotConfigured => format!(
            "the `airway_sandbox` flag is on for this org, but this worker has no \
             isolation backend (OXY_ISOLATION_BACKEND). {not_here}"
        ),
        e if e.retryable() => format!(
            "no isolated environment for this run ({e}). The run failed and can be \
             retried. {not_here}"
        ),
        e => format!("the isolated environment was refused ({e}). {not_here}"),
    }
}

/// The runner's command: no secret in argv or env (they go in `Start`), and
/// its scratch as `TMPDIR` when the grant has one.
fn runner_command(env: &dyn IsolatedEnv) -> Command {
    let command = Command::new([RUNNER_PROGRAM, super::SUBCOMMAND], RUN_TIMEOUT);
    match &env.grant().scratch_dir {
        Some(dir) => command.env("TMPDIR", dir.clone()),
        None => command,
    }
}

/// Exec the runner in `env` and serve its run to the end.
async fn run_in(env: &dyn IsolatedEnv, start: Start, ports: ParentPorts) -> RunnerOutcome {
    let redactor = Redactor::new(&start.secrets);
    let process = match env.exec(runner_command(env)).await {
        Ok(process) => process,
        Err(e) => {
            return RunnerOutcome::failed(
                format!("could not start the runner in its isolated environment: {e}"),
                false,
            );
        }
    };
    let IsolatedProcess {
        stdin,
        stdout,
        mut stderr,
        mut exit,
        kill,
    } = process;
    let stderr = agentic_core::hub_task::spawn_with_hub(async move {
        oxy_isolation::io::read_capped(stderr.as_mut(), STDERR_CAP).await
    });
    let mut outcome = serve_or_kill(stdout, stdin, start, ports, &kill).await;

    let status = match tokio::time::timeout(EXIT_GRACE, &mut exit).await {
        Ok(status) => status,
        Err(_) => {
            kill.kill();
            tokio::time::timeout(EXIT_GRACE, exit)
                .await
                .unwrap_or_else(|_| Err(IsolationError::Backend("the runner never exited".into())))
        }
    };
    let (stderr, truncated) = match tokio::time::timeout(Duration::from_secs(5), stderr).await {
        Ok(Ok(captured)) => captured,
        _ => (Vec::new(), false),
    };
    if let Err(error) = &mut outcome.result
        && !matches!(status, Ok(ExitStatus::Exited(0)))
    {
        let tail = stderr_tail(&stderr, truncated, &redactor);
        let described = with_exit(error, &status, &tail);
        *error = described;
    }
    outcome
}

/// Serve the run; on a cancel, give the runner [`CANCEL_GRACE`] to answer
/// the `Cancel` frame `parent::serve` sends, then kill it.
async fn serve_or_kill<R, W>(
    stdout: R,
    stdin: W,
    start: Start,
    ports: ParentPorts,
    kill: &oxy_isolation::Kill,
) -> RunnerOutcome
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let cancel = ports.cancel.clone();
    let serve = parent::serve(stdout, stdin, start, ports);
    tokio::pin!(serve);
    let grace = async {
        cancel.cancelled().await;
        tokio::time::sleep(CANCEL_GRACE).await;
    };
    tokio::select! {
        outcome = &mut serve => outcome,
        () = grace => {
            kill.kill();
            // A killed runner's stdout ends, so the parent stops reading.
            let reported = match tokio::time::timeout(EXIT_GRACE, &mut serve).await {
                Ok(outcome) => outcome.reported_error,
                Err(_) => false,
            };
            RunnerOutcome::failed(
                format!(
                    "the run was cancelled and its runner did not stop within {} s; \
                     it was killed",
                    CANCEL_GRACE.as_secs()
                ),
                reported,
            )
        }
    }
}

/// The last [`STDERR_TAIL`] bytes of what the runner wrote to stderr,
/// scrubbed of this run's secrets. The whole capture is scrubbed before the
/// tail is cut, so no secret is cut in two and left half-matched; where the
/// capture hit [`STDERR_CAP`], its last line, cut there, is dropped for the
/// same reason.
fn stderr_tail(stderr: &[u8], truncated: bool, redactor: &Redactor) -> String {
    let mut text = String::from_utf8_lossy(stderr).into_owned();
    if truncated {
        text.truncate(text.rfind('\n').unwrap_or(0));
    }
    let scrubbed = redactor.scrub(&text);
    let mut start = scrubbed.len().saturating_sub(STDERR_TAIL);
    while !scrubbed.is_char_boundary(start) {
        start += 1;
    }
    scrubbed[start..].trim().to_string()
}

/// `error` with how the runner exited and `tail`, the scrubbed end of its
/// stderr.
fn with_exit(error: &str, status: &Result<ExitStatus, IsolationError>, tail: &str) -> String {
    let exited = match status {
        Ok(ExitStatus::Exited(code)) => format!("exited with {code}"),
        Ok(ExitStatus::Killed { signal }) => match signal {
            Some(signal) => format!("was killed by signal {signal}"),
            None => "was killed".to_string(),
        },
        Ok(ExitStatus::TimedOut) => "ran past its timeout".to_string(),
        Err(e) => format!("left no exit status ({e})"),
    };
    if tail.is_empty() {
        format!("{error} (the runner {exited})")
    } else {
        format!("{error} (the runner {exited}; stderr: {tail})")
    }
}

#[cfg(test)]
#[path = "isolated_tests.rs"]
mod tests;
