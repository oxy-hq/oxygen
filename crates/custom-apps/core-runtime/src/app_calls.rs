//! `ctx.apps.call`'s port: the function host asks it to run another app's
//! function for one call, and the functions surface, which runs functions,
//! answers (custom-apps functions split F2). Inverted so the host names no
//! part of the surface: the host checks the call's arguments, the cycle and
//! the target app, then hands the rest here.

use std::time::{Duration, Instant};

use oxy_shared::custom_apps_planes::storage::Silo;
use oxy_shared::custom_apps_planes::storage::handoff::HandedFile;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::function_ctx::CtxCaller;

/// The files a call or send names (`{ files }`), as the host checked them
/// against the caller's own storage: at least one, each a key of `source`.
#[derive(Debug, Clone)]
pub struct NamedFiles {
    /// The caller's silo, read as its `ctx.storage.get` reads it.
    pub source: Silo,
    pub keys: Vec<String>,
}

/// The files of one `ctx.apps.send`, to copy before it is queued.
#[derive(Debug, Clone)]
pub struct SentFiles {
    /// The target app, among the caller's org's apps.
    pub app: entity::apps::Model,
    pub function: String,
    /// The sending app's slug.
    pub sender: String,
    /// The event's id, which a repeat of the same `key` has again.
    pub event_id: Uuid,
    /// Whether the caller gave the `key`, so the send may be a repeat.
    pub keyed: bool,
    pub files: NamedFiles,
}

/// What became of a send's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandedOver {
    /// They are in the target's storage; the event names them.
    Copied(Vec<HandedFile>),
    /// The event was already relayed under this id: the send is a repeat, and
    /// nothing was copied or needs writing.
    AlreadySent,
}

/// One call the host admitted: what the callee runs.
#[derive(Debug, Clone)]
pub struct AppCall {
    /// The target app, among the caller's org's apps.
    pub app: entity::apps::Model,
    /// The function of `app` to run.
    pub function: String,
    /// The callee's request body.
    pub body: serde_json::Value,
    /// What the callee's `ctx.caller` reports; its files are set once copied.
    pub caller: CtxCaller,
    /// The files to copy into the callee's storage before it runs.
    pub files: Option<NamedFiles>,
    /// The callee's depth: its caller's next depth.
    pub position: i32,
    /// The first event or invocation of the chain.
    pub root: Uuid,
    /// `timeoutMs`, when the caller gave one.
    pub asked: Option<Duration>,
    /// When the caller's own budget runs out (`None`: no deadline). What it
    /// has left is read from it at each step, as the call waits.
    pub deadline: Option<Instant>,
    /// The calling invocation: the callee's `parent_invocation_id`.
    pub parent: Uuid,
    /// The synchronous chain down to and including the caller.
    pub path: Vec<(String, String)>,
    /// Ends the callee: the caller's own, so a caller that stops takes its
    /// calls with it.
    pub cancel: CancellationToken,
}

/// Where a callee sits in its chain of calls, as the runtime hands it to the
/// callee's host: its position (its caller's next depth), the chain's root,
/// the person behind it and the synchronous chain above it, its caller last.
#[derive(Debug, Clone)]
pub struct ChainPlace {
    pub position: i32,
    pub root: Uuid,
    pub actor: Option<String>,
    /// What a cycle is detected against.
    pub path: Vec<(String, String)>,
}

/// How the callee's run ended, as the caller's answer is made from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppCallReport {
    /// The run's status: `success`, `error`, `timeout`, `shed`, ...
    pub status: &'static str,
    /// The status the callee's function answered.
    pub http_status: u16,
    /// The callee's response body.
    pub body: String,
    /// The run's error text, when it failed.
    pub error: Option<String>,
}

/// Runs a call for one run (the caller's): it holds what that run's calls
/// share — its person, its chain's budget, whether it is itself a callee — so
/// the host hands it only the call.
#[async_trait::async_trait]
pub trait AppCalls: Send + Sync {
    /// Ask the target's door whether the run's person may open `app` here,
    /// take the chain's capacity, run the callee and report how it ended. `Err`
    /// is the caller's refusal or failure text, its `AppCall*` label first.
    async fn call(&self, call: AppCall) -> Result<AppCallReport, String>;
    /// Whether the run's person may open `app` here: the question a call asks
    /// first, and a send (`ctx.apps.send`) asks before it queues. `Err` is the
    /// refusal text; a run with no person is not asked.
    async fn authorize(&self, app: &entity::apps::Model) -> Result<(), String>;
    /// Copy a send's files into its target's storage, once the target is found
    /// able to read them. Asked last of a send's checks, so a refused send
    /// copies nothing. `Err` is the refusal text, its `AppCall*` label first.
    async fn hand_over(&self, send: SentFiles) -> Result<HandedOver, String>;
}
