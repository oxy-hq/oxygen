//! The contract every `oxy_isolation::Isolation` backend keeps, as one suite.
//!
//! A backend's tests call [`contract_tests!`] with an expression that builds a
//! [`Harness`] (or `None` when the backend cannot be reached, which skips every
//! case and says so). The local backend runs it always; the Kubernetes backend
//! runs it against oxy-dev when `OXY_ISOLATION_KUBE_TEST` is set. A new backend
//! (a hosted provider, another runtime) passes this before any caller sees it.
//!
//! The environment a profile under test gives must have a POSIX shell and the
//! usual coreutils on its `PATH` (`sh`, `cat`, `printf`, `sleep`, `ls`, `head`):
//! busybox is enough. A profile that grants `PublicOnly` also needs `nc`.
//!
//! Waits are on conditions with a generous outer bound ([`BOUND`]), never on a
//! measured duration: a slow backend passes, a hung one fails.

use std::sync::Arc;
use std::time::Duration;

use oxy_isolation::{
    AcquireRequest, Capabilities, Command, ExitStatus, IsolatedEnv, IsolatedProcess, Isolation,
    IsolationError, Level, Network, Owner, Profile, Resources,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

mod cases;
mod cases_network;
mod cases_v2;
pub use cases::*;
pub use cases_network::*;
pub use cases_v2::*;

/// The longest any single case waits on a condition before it fails.
pub const BOUND: Duration = Duration::from_secs(180);

/// What a backend hands the suite.
#[derive(Clone)]
pub struct Harness {
    pub isolation: Arc<dyn Isolation>,
    /// A profile the backend serves, with a shell, coreutils and scratch.
    pub profile: Profile,
    /// The resources and network that profile serves; the suite asks for
    /// exactly these.
    pub resources: Resources,
    pub network: Network,
    /// A TTL short enough to watch expire, or `None` to skip the TTL case (a
    /// backend whose reaper runs on a coarse clock).
    pub short_ttl: Option<Duration>,
    /// A command that exits 0 only if it reached the public internet. Run
    /// where the grant enforces `Network::None`, it must fail. `None` skips
    /// the egress case.
    pub egress_probe: Option<Vec<String>>,
    /// A profile whose template enforces `Network::PublicOnly`, if the backend
    /// has one; the `PublicOnly` case acquires it. `None` runs that case on
    /// `profile`, which skips it where `profile` refuses `PublicOnly`.
    pub public_profile: Option<Profile>,
    /// Addresses (`host:port`) a `PublicOnly` environment must not reach, beyond
    /// the private ranges and metadata the suite always checks: the cluster's
    /// DNS and API server, which only the backend can name.
    pub blocked_endpoints: Vec<String>,
    /// An idle timeout short enough to watch end an environment, or `None` to
    /// skip the idle case.
    pub short_idle: Option<Duration>,
    /// The median acquire time the backend must beat (a warm pool: one
    /// second), or `None` to only report it.
    pub acquire_bar: Option<Duration>,
}

impl Harness {
    /// A request for the harness's profile at the backend's own level.
    pub fn request(&self) -> AcquireRequest {
        AcquireRequest {
            profile: self.profile.clone(),
            resources: self.resources,
            network: self.network.clone(),
            ttl: Duration::from_secs(600),
            owner: Owner::Platform,
            min_level: self.isolation.backend().level,
            purpose: "isolation-contract".to_string(),
            idle_timeout: None,
            needs: Capabilities::NONE,
        }
    }

    /// Acquire the harness's request, asserting the grant honours it.
    pub async fn acquire(&self) -> Box<dyn IsolatedEnv> {
        self.acquire_with(self.request()).await
    }

    pub async fn acquire_with(&self, request: AcquireRequest) -> Box<dyn IsolatedEnv> {
        let env = within("acquire", self.isolation.acquire(request.clone()))
            .await
            .unwrap_or_else(|e| panic!("acquire failed: {e}"));
        if let Err(why) = env.grant().satisfies(&request) {
            panic!("the grant does not honour the request: {why}");
        }
        assert!(
            env.grant().level <= self.isolation.backend().level,
            "granted a level above what the backend says it has"
        );
        env
    }
}

/// What a finished command produced.
#[derive(Debug)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Run `command` in `env`, writing `stdin` while draining both outputs, so a
/// backend with back-pressure cannot deadlock the suite.
pub async fn run(env: &dyn IsolatedEnv, command: Command, stdin: &[u8]) -> Ran {
    let process = within("exec", env.exec(command))
        .await
        .unwrap_or_else(|e| panic!("exec failed: {e}"));
    drive(process, stdin)
        .await
        .unwrap_or_else(|e| panic!("the process failed: {e}"))
}

/// Feed and drain `process` to its end.
pub async fn drive(process: IsolatedProcess, stdin: &[u8]) -> Result<Ran, IsolationError> {
    let IsolatedProcess {
        stdin: mut input,
        mut stdout,
        mut stderr,
        exit,
        kill: _,
    } = process;
    let input_bytes = stdin.to_vec();
    let feed = async move {
        // A program that exits without reading all of its input closes the
        // pipe; that is the program's business, not a contract failure.
        let _ = input.write_all(&input_bytes).await;
        let _ = input.shutdown().await;
    };
    let read_out = async {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf).await;
        buf
    };
    let read_err = async {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf).await;
        buf
    };
    let ((), out, err, status) = within("run", async {
        tokio::join!(feed, read_out, read_err, exit)
    })
    .await;
    Ok(Ran {
        status: status?,
        stdout: out,
        stderr: err,
    })
}

/// `fut`, or a panic naming `what` after [`BOUND`].
pub async fn within<F: std::future::Future>(what: &str, fut: F) -> F::Output {
    match tokio::time::timeout(BOUND, fut).await {
        Ok(v) => v,
        Err(_) => panic!("{what} did not finish within {BOUND:?}"),
    }
}

/// `sh -c <script>` with a timeout that never fires in a passing case.
pub fn sh(script: &str) -> Command {
    Command::new(["sh", "-c", script], Duration::from_secs(120))
}

/// Deterministic pseudo-random bytes (xorshift), so a corrupted stream shows.
pub fn noise(len: usize) -> Vec<u8> {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8
        })
        .collect()
}

/// A level one step stronger than `level`, if there is one.
pub fn stronger(level: Level) -> Option<Level> {
    match level {
        Level::Process => Some(Level::MicroVm),
        Level::MicroVm => None,
    }
}

/// One `#[tokio::test]` per contract case, against the harness `$harness`
/// builds (an `Option<Harness>`; `None` skips with a message).
#[macro_export]
macro_rules! contract_tests {
    ($harness:expr) => {
        $crate::contract_tests!(@cases $harness;
            acquire_grants_what_was_asked,
            refuses_a_level_above_the_backend,
            refuses_a_malformed_request,
            refuses_an_unknown_profile,
            stdin_round_trips_through_cat,
            stdout_and_stderr_are_separate,
            exit_codes_propagate,
            env_reaches_the_command,
            a_command_past_its_timeout_is_killed,
            execs_share_one_environment,
            concurrent_execs_do_not_cross,
            environments_do_not_share_scratch,
            release_ends_running_processes,
            the_ttl_ends_an_unreleased_environment,
            no_network_means_no_egress,
            public_only_reaches_public_not_private_or_metadata,
            kill_ends_a_running_command,
            files_round_trip,
            files_are_bounded,
            an_idle_environment_ends,
            attach_finds_the_same_environment,
            refuses_a_capability_it_lacks,
            refuses_a_network_it_cannot_hold,
            no_ambient_credentials,
            acquire_is_fast,
        );
    };
    (@cases $harness:expr; $($case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn $case() {
                let harness: Option<$crate::Harness> = $harness;
                match harness {
                    Some(h) => $crate::$case(&h).await,
                    None => eprintln!(
                        "skipped {}: this backend is not reachable here",
                        stringify!($case)
                    ),
                }
            }
        )*
    };
}
