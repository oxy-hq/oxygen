//! The isolate thread: one current-thread Tokio runtime, one `LocalSet`, one
//! `JsRuntime` with the decision module loaded as `oxy:decision`, serving
//! calls one at a time until the handle is dropped or a call ends the isolate.
//!
//! `JsRuntime` is `!Send`, so it never leaves this thread; the handle talks to
//! it over a channel (the same shape as the function runtime's
//! `isolate_thread`, minus the warm pool and the per-invocation wall clock).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};

use deno_core::{JsRuntime, PollEventLoopOptions, RuntimeOptions, v8};
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionHostError};
use serde::Deserialize;

use super::buffer_budget::budgeted_allocator;
use super::glue::{as_function, bind_module, load_module, text};
use super::seed::{RowDraws, call_seed};
use super::transport::{DecisionIo, check_answer_in, check_call};
use crate::runtime::{
    DecisionCtx, HostCallSender, init_v8, oxy_decision_ext, terminate_near_heap_limit,
};

const BOOTSTRAP_JS: &str = include_str!("bootstrap.js");
/// World mode's half of the dispatcher, spliced into [`BOOTSTRAP_JS`] at [`WORLD_MODE`].
const WORLD_JS: &str = include_str!("world.js");
/// The placeholder in [`BOOTSTRAP_JS`] for [`WORLD_JS`].
const WORLD_MODE: &str = "__OXY_WORLD_MODE__";
/// The placeholder in [`BOOTSTRAP_JS`] for the top level's `Math.random` seed.
const TOP_LEVEL_SEED: &str = "__OXY_TOP_LEVEL_SEED__";
/// The call key the top level's seed is derived from. A loader call's key is
/// `<export>\0<args>`, and an export is a name, so none starts with `\0`.
const TOP_LEVEL_KEY: &str = "\0top-level";
const BOOTSTRAP_NAME: &str = "oxy:decision-bootstrap";

/// [`BOOTSTRAP_JS`] with the module's top-level `Math.random` seeded from the run's seed,
/// as a loader call is (DE-30): under its own key, which no export's call key can be.
fn seeded_bootstrap(seed: u64) -> String {
    let top_level = call_seed(seed, TOP_LEVEL_KEY, 0.0);
    BOOTSTRAP_JS
        .replace(TOP_LEVEL_SEED, &top_level.to_string())
        .replace(WORLD_MODE, WORLD_JS.trim_end())
}

pub(super) type Reply<T> = SyncSender<Result<T, DecisionCallError>>;

pub(super) enum Command {
    Batch {
        export: String,
        header: String,
        data: Vec<u8>,
        reply: Reply<(String, Vec<u8>)>,
    },
    Json {
        export: String,
        args: String,
        reply: Reply<String>,
    },
}

/// What the thread tells the spawner, in this order: the terminate handle as
/// soon as the isolate exists (so a module whose top level never finishes can
/// be stopped), then whether the module loaded.
pub(super) enum Startup {
    Handle(v8::IsolateHandle),
    Loaded(Result<(), DecisionHostError>),
}

pub(super) struct SessionStart {
    pub artifact_js: String,
    pub seed: u64,
    pub heap_bytes: usize,
    /// The loaders' ctx, when the run has one: parked in the op state as a
    /// [`DecisionCtx`] for the life of the session.
    pub read_ctx: Option<HostCallSender>,
    pub stopped: Arc<AtomicBool>,
    /// Set by the near-heap-limit callback; shared with the handle so a
    /// heap kill that does not land is abandoned like a stop.
    pub oom: Arc<AtomicBool>,
    pub commands: Receiver<Command>,
    pub startup: SyncSender<Startup>,
}

/// In the op state while a JSON call (a loader) runs, and only then. The
/// read-only ctx ops refuse without it, so a ctx a loader stashed in module
/// state is inert during a batched call.
pub(crate) struct LoaderCallOpen;

/// The thread body.
pub(super) fn run_thread(mut start: SessionStart) {
    // A live isolate, counted like a function's for as long as the thread runs.
    let _isolate = oxy_telemetry::metrics::sources::IsolateGuard::enter();
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = start
                .startup
                .send(Startup::Loaded(Err(DecisionHostError::Spawn(format!(
                    "no isolate runtime: {e}"
                )))));
            return;
        }
    };
    let local = tokio::task::LocalSet::new();
    let mut session = match local.block_on(&rt, Session::open(&mut start)) {
        Ok(session) => session,
        Err(e) => {
            let _ = start.startup.send(Startup::Loaded(Err(e)));
            return;
        }
    };
    let _ = start.startup.send(Startup::Loaded(Ok(())));
    while let Ok(command) = start.commands.recv() {
        if !local.block_on(&rt, session.serve(command)) {
            break;
        }
    }
}

/// How a call left the isolate, when it did not answer.
pub(super) enum Fatal {
    HeapLimit,
    Terminated,
    /// An error that escaped the dispatcher (a promise that never settles, a
    /// failed event loop). The isolate is still usable.
    Js(String),
}

/// A dispatch, sorted: the module answered, or the call failed (and whether
/// the isolate survives it).
enum Settled {
    Answered(Outcome),
    Failed(DecisionCallError, bool),
}

/// What the dispatcher in `bootstrap.js` answers.
#[derive(Deserialize)]
struct Outcome {
    kind: String,
    #[serde(default)]
    row: Option<f64>,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    json: Option<String>,
}

struct Session {
    runtime: JsRuntime,
    dispatch: v8::Global<v8::Function>,
    oom: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
    seed: u64,
}

impl Session {
    async fn open(start: &mut SessionStart) -> Result<Self, DecisionHostError> {
        let spawn = |what: &str, e: &dyn std::fmt::Display| {
            DecisionHostError::Spawn(format!("{what}: {e}"))
        };
        // The heap ceiling counts only the JS heap; array-buffer backing
        // stores are capped separately, at the same budget, by the allocator.
        let create_params = v8::CreateParams::default()
            .heap_limits(0, start.heap_bytes)
            .array_buffer_allocator(budgeted_allocator(start.heap_bytes));
        // V8's flags, before this or any isolate exists: this one may be the
        // process's first.
        init_v8();
        let mut runtime = JsRuntime::try_new(RuntimeOptions {
            extensions: vec![oxy_decision_ext::init()],
            create_params: Some(create_params),
            ..Default::default()
        })
        .map_err(|e| spawn("no isolate", &e))?;
        let oom = Arc::clone(&start.oom);
        terminate_near_heap_limit(&mut runtime, Arc::clone(&oom));
        let has_ctx = start.read_ctx.is_some();
        if let Some(calls) = start.read_ctx.take() {
            let ctx = DecisionCtx::new(calls, Arc::clone(&start.stopped));
            runtime.op_state().borrow_mut().put(ctx);
        }
        let handle = runtime.v8_isolate().thread_safe_handle();
        let _ = start.startup.send(Startup::Handle(handle));

        // Before the module: the shim must be in place when its top level runs.
        let bind = runtime
            .execute_script(BOOTSTRAP_NAME, seeded_bootstrap(start.seed))
            .map_err(|e| spawn("the bootstrap failed", &e))?;
        let bind = as_function(&mut runtime, bind)
            .ok_or_else(|| DecisionHostError::Spawn("the bootstrap is not a function".into()))?;

        let namespace =
            load_module(&mut runtime, std::mem::take(&mut start.artifact_js), &oom).await?;
        let dispatch = bind_module(&mut runtime, &bind, &namespace, has_ctx).await?;
        Ok(Self {
            runtime,
            dispatch,
            oom,
            stopped: Arc::clone(&start.stopped),
            seed: start.seed,
        })
    }

    /// Serve one command. `false` when the isolate is finished: it was
    /// stopped or ran out of heap, and the thread should end.
    async fn serve(&mut self, command: Command) -> bool {
        if self.stopped.load(Ordering::SeqCst) {
            match command {
                Command::Batch { reply, .. } => {
                    reply_with(reply, Err(DecisionCallError::Terminated))
                }
                Command::Json { reply, .. } => {
                    reply_with(reply, Err(DecisionCallError::Terminated))
                }
            }
            return false;
        }
        match command {
            Command::Batch {
                export,
                header,
                data,
                reply,
            } => {
                let (answer, alive) = self.batch(&export, header, data).await;
                reply_with(reply, answer);
                alive
            }
            Command::Json {
                export,
                args,
                reply,
            } => {
                let (answer, alive) = self.json(&export, args).await;
                reply_with(reply, answer);
                alive
            }
        }
    }

    async fn batch(
        &mut self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> (Result<(String, Vec<u8>), DecisionCallError>, bool) {
        let shape = |why: String| DecisionCallError::Shape {
            export: export.to_string(),
            why,
        };
        let (facts, world) = match check_call(&header, &data) {
            Ok(checked) => checked,
            Err(why) => return (Err(shape(why)), true),
        };
        // A world module draws nothing: it has no `batch.random`.
        let keys = facts.keys.filter(|_| !world);
        let draws = keys.map(|keys| RowDraws {
            seed: self.seed,
            export: export.to_string(),
            t: facts.t,
            keys,
        });
        self.runtime.op_state().borrow_mut().put(DecisionIo {
            header: Some(header),
            columns: Some(data),
            rows: facts.rows,
            world,
            answer: None,
            draws,
        });
        // No `Math.random` seed: a batched export draws through
        // `batch.random(row)`, and `Math.random` refuses there (and in a world call).
        let mode = if world { "world" } else { "batch" };
        let outcome = self.invoke(export, 0, mode, String::new()).await;
        // Taken away whatever happened, so nothing carries into the next call.
        let io = self
            .runtime
            .op_state()
            .borrow_mut()
            .try_take::<DecisionIo>();
        if let Settled::Failed(e, alive) = settle(export, outcome) {
            return (Err(e), alive);
        }
        let answer = match io.and_then(|io| io.answer) {
            Some((header, data)) => check_answer_in(&header, &data, facts.rows, world)
                .map(|()| (header, data))
                .map_err(shape),
            None => Err(shape("the module answered nothing".into())),
        };
        (answer, true)
    }

    async fn json(
        &mut self,
        export: &str,
        args: String,
    ) -> (Result<String, DecisionCallError>, bool) {
        let is_array = serde_json::from_str::<serde_json::Value>(&args).is_ok_and(|v| v.is_array());
        if !is_array {
            let why = "the loader's arguments are not a JSON array".to_string();
            return (
                Err(DecisionCallError::Shape {
                    export: export.to_string(),
                    why,
                }),
                true,
            );
        }
        let seed = call_seed(self.seed, &format!("{export}\0{args}"), 0.0);
        self.runtime.op_state().borrow_mut().put(LoaderCallOpen);
        let outcome = self.invoke(export, seed, "json", args).await;
        let _ = self
            .runtime
            .op_state()
            .borrow_mut()
            .try_take::<LoaderCallOpen>();
        match settle(export, outcome) {
            Settled::Answered(outcome) => (Ok(outcome.json.unwrap_or_else(|| "null".into())), true),
            Settled::Failed(e, alive) => (Err(e), alive),
        }
    }

    /// Call the dispatcher and drive the event loop until it settles.
    async fn invoke(
        &mut self,
        export: &str,
        seed: u32,
        mode: &str,
        args: String,
    ) -> Result<Outcome, Fatal> {
        let argv = {
            let rt = &mut self.runtime;
            deno_core::scope!(scope, rt);
            let seed: v8::Local<v8::Value> = v8::Number::new(scope, f64::from(seed)).into();
            let seed = v8::Global::new(scope, seed);
            [
                text(scope, export)?,
                seed,
                text(scope, mode)?,
                text(scope, &args)?,
            ]
        };
        let called = Box::pin(self.runtime.call_with_args(&self.dispatch, &argv));
        let value = self
            .runtime
            .with_event_loop_promise(called, PollEventLoopOptions::default())
            .await
            .map_err(|e| self.fatal(e.to_string()))?;
        let rt = &mut self.runtime;
        deno_core::scope!(scope, rt);
        let local = v8::Local::new(scope, value);
        deno_core::serde_v8::from_v8::<Outcome>(scope, local)
            .map_err(|e| Fatal::Js(format!("the dispatcher answered an unreadable value: {e}")))
    }

    /// Which way a call that did not answer ended. The heap flag first: the
    /// near-limit callback terminates too, so a heap kill also looks stopped.
    fn fatal(&self, error: String) -> Fatal {
        if self.oom.load(Ordering::SeqCst) {
            Fatal::HeapLimit
        } else if self.stopped.load(Ordering::SeqCst) {
            Fatal::Terminated
        } else {
            Fatal::Js(error)
        }
    }
}

/// Sort a dispatch: the module's own answer, its throw or bad shape (the
/// isolate lives on), or a stop or heap kill (it does not).
fn settle(export: &str, outcome: Result<Outcome, Fatal>) -> Settled {
    let failed = |e| Settled::Failed(e, true);
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(Fatal::HeapLimit) => return Settled::Failed(DecisionCallError::HeapLimit, false),
        Err(Fatal::Terminated) => return Settled::Failed(DecisionCallError::Terminated, false),
        Err(Fatal::Js(why)) => {
            return failed(DecisionCallError::Thrown {
                export: export.to_string(),
                row: None,
                why,
            });
        }
    };
    let why = outcome.why.clone().unwrap_or_default();
    match outcome.kind.as_str() {
        "ok" => Settled::Answered(outcome),
        "shape" => failed(DecisionCallError::Shape {
            export: export.to_string(),
            why,
        }),
        _ => failed(DecisionCallError::Thrown {
            export: export.to_string(),
            row: outcome.row.map(|r| r as usize),
            why,
        }),
    }
}

fn reply_with<T>(reply: Reply<T>, answer: Result<T, DecisionCallError>) {
    // The caller may have gone (its thread unwound); nothing to tell it then.
    let _ = reply.send(answer);
}
