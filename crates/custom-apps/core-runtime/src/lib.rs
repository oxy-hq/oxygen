//! The function runtime's vocabulary: what an Oxy Function may do where it
//! runs, a run's captured log line and the producing half of the live tail,
//! and the port every caller queues a run through. Cut out of `oxy-custom-apps`
//! in custom-apps split C3, a sibling of it at the same tier: it names nothing
//! of `oxy-custom-apps`, and `oxy-custom-apps` names nothing of it. The
//! surfaces (`oxy-api-custom-apps*`) and `oxy-server` name both.
//!
//! - [`env_policy`]: the environment policy, one decision per host op, and the
//!   SQL fences of a function's isolated homes (custom-apps split B2b). The
//!   planes and their modes are kernel vocabulary
//!   (`oxy_shared::custom_apps_planes`); the snapshot window read stays in
//!   `oxy-custom-apps` (`planes::airhouse::snapshot_window`) and the surface
//!   hands its result in.
//! - [`log_line`], [`tail`]: a function run's captured log line, and the
//!   producing half of an environment's live tail (events, follower, watched
//!   gate, leases); the serve surface holds the route that streams it (B5).
//! - [`function_runs`]: a queued function run as the platform reads it, the
//!   promote checks' check-run port (`CheckRuns`) and the `FunctionRuns` port
//!   every other caller queues a run through (domain CA3, B4).
//! - [`function_trigger`]: why a one-off function job was queued, what the
//!   queue reads back, and the `FunctionRuns` port's vocabulary.
//! - [`function_manifest`]: what a function's manifest entry declares, as the
//!   host, the environment schedules and the app events read it, and the
//!   retry policy and webhook contract it resolves to (custom-apps split
//!   C6-prep).
//! - [`function_pauses`]: an operator's pauses on one app's functions (the stored
//!   map, what still holds at an instant, set and clear), which the console's
//!   route writes and the admission stage and the webhook intake read.
//! - [`oltp_state`]: a sandbox's own OLTP schema as its row records it, and
//!   the `ctx.oltp` home that makes (custom-apps split C6-prep).
//! - [`read_plane`]: the read plane's mode, wire contract and the
//!   `ReadPlaneCache` port the serve surface's listener drives this process's
//!   result cache through (custom-apps split C7-prep).
//! - [`host_error`], [`failure_signal`], [`url_shape`]: a failed `ctx.*` call
//!   or invocation as a kind beside its text, and the failure without its
//!   payload (kind and fingerprint) that pages, down from the function host
//!   with custom-apps split C8-prep, so the demo seed's invocation history
//!   fingerprints by the runner's own rule without naming the host.
//! - [`function_host`], [`function_ctx`], [`isolate_heap`], and the read
//!   plane's [`read_plane::class`] and [`read_plane::recorder`]: the function
//!   ABI, what the V8 runtime, the function host and the functions surface all
//!   name and none of them owns (custom-apps functions split F1); and
//!   [`app_calls`], `ctx.apps.call`'s port, which the host asks and the
//!   surface answers (F2); and [`function_host_factory`], the port a host is
//!   built through, which the surface and the decision code ask and the
//!   host answers (F3).
//! - [`call_trace`]: the per-invocation call-trace collector and the
//!   `InvocationMeters` it rides, which the isolate fills and the surface
//!   reads back once a run settles (F3b); and [`isolate_engine`], the port a
//!   run reaches the V8 runtime through, which the surface asks and the
//!   runtime answers (F3b).
//! - [`destinations`]: where a `ctx.warehouse` / `ctx.tx` write would land and
//!   whether the function may write there, which the host enforces and
//!   `oxy migrate`'s preflight checks live manifests with (F3b).

pub mod app_calls;
pub mod call_trace;
pub mod destinations;
pub mod env_policy;
pub mod failure_signal;
pub mod function_ctx;
pub mod function_host;
pub mod function_host_factory;
pub mod function_limits;
pub mod function_manifest;
pub mod function_pauses;
pub mod function_runs;
pub mod function_trigger;
pub mod host_error;
pub mod isolate_engine;
pub mod isolate_heap;
pub mod log_line;
pub mod mail_intake;
pub mod mail_record;
pub mod oltp_state;
pub mod read_plane;
pub mod sql_shape;
pub mod tail;
pub mod url_shape;
