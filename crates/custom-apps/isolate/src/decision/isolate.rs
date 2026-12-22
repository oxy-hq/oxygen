//! [`DecisionIsolate`]: the handle a decision run holds. Blocking calls over a
//! channel to the isolate thread (`session`), and a thread-safe terminate.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use deno_core::v8;
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionHostError};

use super::session::{self, Command, SessionStart, Startup};
use crate::runtime::{
    HostCallSender, MIN_SESSION_HEAP_MB, TIMEOUT_GRACE, serve_host_calls, session_heap_limit_bytes,
};
use oxy_custom_apps_runtime::function_host::FunctionHost;

/// How long a module's top-level statements may run while the isolate opens.
/// A bundle that defines exports finishes in milliseconds; one that does not
/// finish in this long is looping, and is stopped.
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// How often a waiting call checks whether the isolate was stopped.
const STOP_POLL: Duration = Duration::from_millis(50);

/// The only exports [`DecisionIsolate::call_json`] calls: the loaders, which
/// receive the read-only `ctx`. A policy or business logic never does.
pub const LOADER_EXPORTS: [&str; 3] = ["initialState", "currentParameters", "sampler"];

/// What an isolate is opened with.
#[derive(Debug, Clone)]
pub struct IsolateOpts {
    /// The run's seed. Every call's `Math.random` restarts from a seed derived
    /// from it (`seed.rs`).
    pub seed: u64,
    /// The heap ceiling, in MiB: the run's effective `OXY_DECISION_HEAP_MB`.
    pub heap_mb: u32,
    /// The read-only `ctx` the JSON calls (`initialState`,
    /// `currentParameters`, `sampler`) receive. `None`: they receive
    /// `undefined`. Batched calls never receive one either way.
    pub read_ctx: Option<ReadCtx>,
}

/// The read-only `ctx` of a decision run's loaders: `query`,
/// `semantic.query`, `oltp.query`, `airhouse.query` and `log`, sent to a
/// [`FunctionHost`] over the function runtime's broker channel. Every write a
/// function's ctx has refuses with "decision models read only"
/// (`bootstrap.js`), and the ops answer only during a loader call.
#[derive(Clone)]
pub struct ReadCtx {
    pub(super) calls: HostCallSender,
}

impl ReadCtx {
    /// Reads served by `host`, on a broker task of the current Tokio runtime
    /// that lives as long as the isolate does.
    pub fn serving(host: Arc<dyn FunctionHost>) -> Self {
        Self {
            calls: serve_host_calls(host),
        }
    }
}

/// A ctx with no host behind it: every read answers "function host
/// unavailable".
impl Default for ReadCtx {
    fn default() -> Self {
        Self {
            calls: HostCallSender::closed(),
        }
    }
}

impl std::fmt::Debug for ReadCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReadCtx")
    }
}

/// Stops the isolate from any thread. Cloneable, so a run's wall-time timer
/// and its cancel watcher can each hold one.
#[derive(Clone)]
pub struct DecisionTerminate {
    handle: v8::IsolateHandle,
    stopped: Arc<AtomicBool>,
    /// Set by the near-heap-limit callback, which terminates too.
    oom: Arc<AtomicBool>,
}

impl DecisionTerminate {
    /// Interrupt whatever the isolate is running, compute-only loops
    /// included. The call in flight answers
    /// [`DecisionCallError::Terminated`], and so does the next call if none
    /// was; the isolate is gone after that.
    pub fn terminate(&self) {
        // Flag first: the isolate thread reads it to tell a stop from a throw.
        self.stopped.store(true, Ordering::SeqCst);
        self.handle.terminate_execution();
    }
}

/// One decision module, loaded as `oxy:decision` on its own isolate thread,
/// for the life of a run. Dropping it ends the thread once the call in flight
/// (if any) returns.
pub struct DecisionIsolate {
    commands: mpsc::Sender<Command>,
    stop: DecisionTerminate,
    /// Set when a call outlived [`TIMEOUT_GRACE`] after a stop and its thread
    /// was left behind; every later call answers `Gone` without waiting.
    abandoned: AtomicBool,
}

impl DecisionIsolate {
    /// Start the thread, create the isolate under `opts.heap_mb`, install the
    /// purity shim and evaluate `artifact_js`. Blocks until the module has
    /// loaded.
    pub fn spawn(artifact_js: String, opts: IsolateOpts) -> Result<Self, DecisionHostError> {
        let heap_bytes = session_heap_limit_bytes(opts.heap_mb).ok_or_else(|| {
            DecisionHostError::Spawn(format!(
                "a heap of {} MiB is below the {MIN_SESSION_HEAP_MB} MiB an isolate needs",
                opts.heap_mb
            ))
        })?;
        let stopped = Arc::new(AtomicBool::new(false));
        let oom = Arc::new(AtomicBool::new(false));
        let (commands, command_rx) = mpsc::channel();
        // Room for both startup messages, so the thread never blocks on a
        // spawner that gave up waiting.
        let (startup_tx, startup) = mpsc::sync_channel(2);
        let start = SessionStart {
            artifact_js,
            seed: opts.seed,
            heap_bytes,
            read_ctx: opts.read_ctx.map(|ctx| ctx.calls),
            stopped: Arc::clone(&stopped),
            oom: Arc::clone(&oom),
            commands: command_rx,
            startup: startup_tx,
        };
        // The spawner's span, entered for the thread's life: `ctx.log` events
        // without an enclosing span are dropped by the span collector.
        let span = tracing::Span::current();
        // The spawner's hub too (the custom-app hub the host opens under), so a module's
        // errors on this thread stay tagged as a custom app's.
        let hub = sentry::Hub::current();
        std::thread::Builder::new()
            .name("oxy-decision".into())
            .spawn(move || sentry::Hub::run(hub, || span.in_scope(|| session::run_thread(start))))
            .map_err(|e| DecisionHostError::Spawn(format!("no isolate thread: {e}")))?;

        let ended = || DecisionHostError::Spawn("the isolate thread ended while starting".into());
        let handle = match startup.recv() {
            Ok(Startup::Handle(handle)) => handle,
            Ok(Startup::Loaded(Err(e))) => return Err(e),
            Ok(Startup::Loaded(Ok(()))) | Err(_) => return Err(ended()),
        };
        let stop = DecisionTerminate {
            handle,
            stopped,
            oom,
        };
        match startup.recv_timeout(LOAD_TIMEOUT) {
            Ok(Startup::Loaded(Ok(()))) => Ok(Self {
                commands,
                stop,
                abandoned: AtomicBool::new(false),
            }),
            Ok(Startup::Loaded(Err(e))) => Err(e),
            Ok(Startup::Handle(_)) | Err(RecvTimeoutError::Disconnected) => Err(ended()),
            Err(RecvTimeoutError::Timeout) => {
                stop.terminate();
                Err(DecisionHostError::ModuleLoad(format!(
                    "its top-level statements did not finish within {} s",
                    LOAD_TIMEOUT.as_secs()
                )))
            }
        }
    }

    /// Call the batched export `export` with one packed batch
    /// ([`super::transport`]); answer its packed columns. Blocks. The export
    /// receives the batch as its only argument — never a `ctx`. A batch whose
    /// header carries `world` is a world call instead (`world_transport`): the
    /// export gets the args it names (frames, a frozen `cx`, strings) and
    /// answers one frame, packed under `out` with typed columns.
    pub fn call(
        &self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Command::Batch {
            export: export.to_string(),
            header,
            data,
            reply,
        })?;
        self.await_answer(answer)
    }

    /// Call `export(ctx, ...args)` with `args_json` a JSON array, await it if
    /// it is async, and answer its result as JSON. For the loaders
    /// (`initialState`, `currentParameters`, `sampler`): `ctx` is the
    /// read-only one when the isolate was opened with
    /// [`IsolateOpts::read_ctx`], else `undefined`. `Math.random` restarts
    /// from (seed, export, `args_json`). Blocks.
    pub fn call_json(&self, export: &str, args_json: String) -> Result<String, DecisionCallError> {
        if !LOADER_EXPORTS.contains(&export) {
            return Err(DecisionCallError::Shape {
                export: export.to_string(),
                why: format!(
                    "only the loaders ({}) are called with a ctx",
                    LOADER_EXPORTS.join(", ")
                ),
            });
        }
        let (reply, answer) = mpsc::sync_channel(1);
        self.send(Command::Json {
            export: export.to_string(),
            args: args_json,
            reply,
        })?;
        self.await_answer(answer)
    }

    /// Stop the isolate from any thread (see [`DecisionTerminate::terminate`]).
    pub fn terminate(&self) {
        self.stop.terminate();
    }

    /// A handle that stops this isolate, for a thread that does not hold it.
    pub fn terminate_handle(&self) -> DecisionTerminate {
        self.stop.clone()
    }

    fn send(&self, command: Command) -> Result<(), DecisionCallError> {
        if self.abandoned.load(Ordering::SeqCst) {
            return Err(DecisionCallError::Gone);
        }
        self.commands
            .send(command)
            .map_err(|_| DecisionCallError::Gone)
    }

    /// Wait for the isolate's answer — without bound while it runs, and for
    /// at most [`TIMEOUT_GRACE`] once it has been stopped or has hit its heap
    /// ceiling (whose callback terminates it the same way).
    ///
    /// `terminate_execution` cannot stop everything: code with no interrupt
    /// check (a V8 150.4 TurboFan loop, see `limits_tests`) runs on. Past the
    /// grace the call answers `Terminated` and the thread is left to finish
    /// on its own, counted as abandoned — the function runtime's broker does
    /// the same.
    fn await_answer<T>(
        &self,
        answer: Receiver<Result<T, DecisionCallError>>,
    ) -> Result<T, DecisionCallError> {
        let mut deadline: Option<Instant> = None;
        loop {
            match answer.recv_timeout(STOP_POLL) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => return Err(DecisionCallError::Gone),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let ending =
                self.stop.stopped.load(Ordering::SeqCst) || self.stop.oom.load(Ordering::SeqCst);
            if !ending {
                continue;
            }
            let deadline = *deadline.get_or_insert_with(|| Instant::now() + TIMEOUT_GRACE);
            if Instant::now() >= deadline {
                self.abandon();
                return Err(DecisionCallError::Terminated);
            }
        }
    }

    fn abandon(&self) {
        if self.abandoned.swap(true, Ordering::SeqCst) {
            return;
        }
        // Deliberate, and worth counting: see `runtime::abandoned_isolates`.
        let abandoned_total = oxy_telemetry::metrics::sources::isolate_abandoned();
        tracing::warn!(
            abandoned_total,
            grace_secs = TIMEOUT_GRACE.as_secs(),
            "decision isolate thread did not stop after termination; detaching it"
        );
    }
}
