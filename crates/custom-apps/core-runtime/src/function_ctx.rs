//! The values that cross into and out of a function run: the `ctx` the
//! isolate is handed, the request and response, the row caps, the error
//! the route handler maps onto an SSE `error` frame, and how a run ended
//! ([`RunOutcome`]). Part of the function ABI beside `function_host`
//! (custom-apps functions split F1): the runtime, the host and the surface
//! all name these, and none of them owns them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Per-invocation context handed to the isolate. Built fresh for every
/// invocation from the resolved identity (design doc §11.7) — never cached
/// across invocations.
#[derive(Debug, Clone, Serialize)]
pub struct InvocationCtx {
    pub user: CtxUser,
    pub env: BTreeMap<String, String>,
    /// `ctx.airhouse.schema` — the app's own Airhouse schema, present only when
    /// the function declared the `airhouse` capability.
    #[serde(rename = "airhouseSchema", skip_serializing_if = "Option::is_none")]
    pub airhouse_schema: Option<String>,
    /// `ctx.channel` (and its alias `ctx.environment`, the environments
    /// design's name): the app environment this invocation runs in —
    /// `"production"`, or `"staging"`, where the host holds every write
    /// (`custom_apps_functions::env_policy`).
    pub channel: String,
    /// `ctx.app.buildId`: the `app_builds.id` of the build this invocation
    /// runs — the same UUID the browser shell injects as
    /// `window.__OXY_APP__.buildId`, so a server-side record and a browser
    /// one about the same build join on it. Set once, when the invocation
    /// starts; `__buildCtx` freezes `ctx.app`.
    #[serde(rename = "buildId")]
    pub build_id: uuid::Uuid,
    /// The event whose delivery started this invocation, when one did: what a
    /// publish from it chains from (`causationid`, `rootid`, `depth`, `actor`).
    /// `None` for every other trigger. The host's alone — a function learns
    /// the event from its input, never from `ctx`, so it is not serialized.
    #[serde(skip)]
    pub event: Option<EventCause>,
    /// `ctx.delivery`: which attempt of an event's delivery this invocation
    /// is (`{ attempt, maxAttempts, listener }`). Absent, so `undefined` in
    /// the isolate, for every other trigger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<CtxDelivery>,
    /// `ctx.caller`: the app, function and invocation whose `ctx.apps.call` or
    /// `ctx.apps.send` started this invocation. `None` (`null` in the isolate)
    /// for every other trigger. The host's alone; attribution, never authority.
    pub caller: Option<CtxCaller>,
    /// `ctx.task`: the task the app queued for this function
    /// (`ctx.tasks.enqueue`) that started this invocation. Absent, so
    /// `undefined` in the isolate, for every other trigger.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<CtxTask>,
    /// `ctx.mail`: where this app environment receives email, bound on every
    /// invocation while `OXY_MAIL_IN_DOMAIN` is set and the address fits.
    /// Data, not a host op: a function that builds a "send your invoices to"
    /// line reads it, and it grants nothing. Absent, so `undefined` in the
    /// isolate, otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail: Option<CtxMail>,
    /// Whether this invocation is a callee, which runs on its root's admission
    /// and holds a nested permit its caller took (`limits::try_nested`)
    /// instead of taking an org and a global one (`runtime::run_in`). Never
    /// reaches the isolate.
    #[serde(skip)]
    pub nested: bool,
}

/// Who called this function with `ctx.apps.call` or `ctx.apps.send`, as the
/// host knows it. `actor` is the caller's verified actor (the person whose
/// action started the chain, when one did), for attribution only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CtxCaller {
    pub app: String,
    pub function: String,
    #[serde(rename = "invocationId")]
    pub invocation_id: uuid::Uuid,
    pub actor: Option<String>,
    /// The files that came with the call, as copies in this app's own storage.
    /// Absent from `ctx.caller` when none did.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<oxy_shared::custom_apps_planes::storage::handoff::HandedFile>,
}

/// `ctx.task`: the task that started an invocation, as the app queued it
/// (`ctx.tasks.enqueue`, app function tasks design §2.1). The key and ref are
/// the app's own identifiers; `attempt` is the queue's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CtxTask {
    /// The key the task was queued under: a live task holding it absorbed any
    /// other enqueue with it.
    pub key: String,
    /// What the enqueue handed over beside the key, if anything.
    /// Absent from `ctx.task` when the enqueue gave none.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Which run of the task this is, 1 for the first: every claim of the task
    /// counts, a retry its `retries` policy made and a re-run after a worker
    /// was lost alike, so a handler sees each time it runs.
    pub attempt: i64,
    /// The run that queued it.
    pub enqueued_by: CtxTaskEnqueuer,
}

/// `ctx.mail`: the address this app environment receives email at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CtxMail {
    pub address: String,
}

/// The run that queued a task: the app's own function and its invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CtxTaskEnqueuer {
    pub function: String,
    pub invocation_id: uuid::Uuid,
}

/// The event an invocation handles, as a publish from it chains from it (app
/// events design §6.1, §6.4): the publish's `causationid` is `id`, its `rootid`
/// is `root_id`, its depth is `depth + 1`, and it inherits `actor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCause {
    pub id: uuid::Uuid,
    /// The event's type: `locations/statement.uploaded`, or
    /// `table:<table>` for a table change (the host's loop guard and
    /// `ctx.tables.changes` read it).
    pub event_type: String,
    pub root_id: uuid::Uuid,
    pub depth: i32,
    pub actor: Option<String>,
}

/// One org team the caller belongs to, as surfaced through `ctx.user.teams`.
///
/// **Scoped to the app's own org.** A team the caller holds in some *other* org
/// is never reported here — the same user in two tenants must not learn one
/// tenant's team names from the other's app.
#[derive(Debug, Clone, Serialize)]
pub struct CtxTeam {
    pub id: String,
    pub name: String,
}

/// Where this invocation's identity came from.
///
/// The distinction is **"is there a caller to attribute this to"**, not "did a
/// human cause it". Every background path runs under the org **owner's**
/// `user_id` (the invocation row needs a non-null FK, and `ctx.secrets` needs a
/// `created_by`) and carries no caller — including an operator's manual
/// **Run now**, which `QueuedFunctionRuns` deliberately routes down the same
/// system path under the owner identity, with no caller context beyond whatever
/// `input` the trigger was given. So a person may well have clicked; the platform
/// simply did not carry who through the task queue.
///
/// A function that branches on identity — "email the person who clicked", "show
/// the admin view" — has to be able to tell the two apart, and an email-sniffing
/// check (`endsWith("@system.oxy")`) is exactly the kind of heuristic that
/// silently stops working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CtxIdentityKind {
    /// A signed-in human called the function over its HTTP route.
    User,
    /// No caller to attribute it to: a schedule tick, an Airway transform step,
    /// or an operator's manual **Run now** (which the job trigger routes down
    /// this same path). Every *caller* field (`name`, `picture`, `orgRole`,
    /// `teams`) is absent, and `email` is the synthetic
    /// `schedule+<fn>@system.oxy`.
    ///
    /// A manual run therefore cannot reach the operator who triggered it —
    /// `run_function_job` discards the authenticated user, and the task payload
    /// has nowhere to put it. Threading it through is a real follow-up, and a
    /// behaviour change: the run would then execute under that operator's
    /// authority rather than the owner's.
    System,
    /// A bound frontline **device** — a store till or tablet — called the
    /// function's route with its own short-lived device token, nobody signed
    /// in. Only a function that declared `"devices": true` is reachable this
    /// way, and only in production.
    ///
    /// Not a person and not the platform: `id` is the device's id (never a
    /// `users.id`), `email`, `name`, `picture`, `appRole` and `orgRole` are
    /// absent, `teams` is empty, `reach` is the device's own location (or
    /// nowhere), and [`CtxUser::device`] says which device. The run reaches
    /// the app's own data as a person's call does, never with a workspace
    /// role, and may not call another app, publish an event, use an
    /// `oxygen` / `platform` host op, read `ctx.org.people()`, notify or write
    /// a secret (the broker refuses them). With `org.read` declared, its
    /// `ctx.org.places()` and `ctx.org.assignments()` answer its own
    /// location's slice, and are refused for a device placed nowhere.
    Device,
}

/// `ctx.user.device`: which frontline device called, present exactly when
/// `ctx.user.kind == "device"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CtxDevice {
    /// The device's row id (`org_kiosk_devices.id`), the same as `ctx.user.id`.
    pub id: String,
    /// The location the admin placed the device at, when there is one.
    #[serde(rename = "locationId")]
    pub location_id: Option<String>,
    /// The org the device is enrolled in — always the app's org.
    #[serde(rename = "orgId")]
    pub org_id: String,
    /// The admin's label for the device ("Front till").
    pub name: String,
}

/// The identity of whoever (or whatever) invoked this function.
///
/// Assembled server-side from the authenticated session on every invocation and
/// never cached across them, so **nothing here is client-supplied** — that is
/// the whole point of reading identity from `ctx` rather than from the request
/// body. See `internal-docs/custom-apps-user-identity.md` for the full contract
/// and for what the *client* side (`useShellContext`) can and cannot be trusted
/// for.
#[derive(Debug, Clone, Serialize)]
pub struct CtxUser {
    /// `users.id`. On a system invocation this is the org owner's id, not a
    /// caller — check `kind` before attributing anything to it.
    pub id: String,
    /// `users.email`, or the synthetic `schedule+<fn>@system.oxy` when
    /// `kind == "system"`.
    ///
    /// `None` — serialized as `ctx.user.email === null` — for a frontline
    /// worker enrolled without a mailbox. Deliberately NOT flattened to `""`:
    /// a function branching on "can I email this person" must be able to tell
    /// "no address" from "an address that happens to be empty", and an app that
    /// passes `""` to `ctx.email.send` gets an SES rejection instead of an
    /// obvious `null` check. See `internal-docs/frontline-identity.md`.
    pub email: Option<String>,
    /// The org that owns this app — the tenant boundary for any query the
    /// function runs.
    ///
    /// Serialized as `orgId`. Before 2026-08-21 this went out as `org_id`,
    /// which meant the documented `ctx.user.orgId` was `undefined` — a silent
    /// footgun for any SQL filtering on it. `__buildCtx` still mirrors the old
    /// `org_id` key so functions written against the shipped behaviour keep
    /// working.
    #[serde(rename = "orgId")]
    pub org_id: String,
    /// `users.name` — display identity, absent on a system invocation.
    ///
    /// Free text the user controls. Fine for a greeting or an audit row; never
    /// a key, and never interpolated into SQL or HTML without escaping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `users.picture` — an avatar URL, absent when unset or on a system
    /// invocation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// The caller's role **within this app** — `"admin"`, `"member"`, or absent.
    /// Server-derived: `"admin"` is `Ring::AppAdmin` in `oxy-authz` (an app grant,
    /// org owner/admin, or staff break-glass), and `"member"` is any grant the
    /// caller holds on the app — **direct (`app_members`) or through a team they
    /// belong to (`app_team_grants` × `org_team_members`)**. An app gates its
    /// privileged surface on this rather than on a client-side flag or a
    /// hard-coded email allowlist.
    ///
    /// A **system** invocation runs under the org owner, so this reads `"admin"`
    /// there — a schedule has owner authority by construction. Gate on `kind`
    /// too if a surface must be human-only.
    #[serde(rename = "appRole", skip_serializing_if = "Option::is_none")]
    pub app_role: Option<String>,
    /// The caller's role in the owning **org** — `"owner"`, `"admin"`, or
    /// `"member"`; absent when they reach the app without an org membership
    /// (Oxy staff on break-glass) or on a system invocation.
    ///
    /// A *fact* read straight off `org_members.role`, not an authorization
    /// verdict: org standing and app standing are different rings, and an app
    /// admin need not be an org Admin. Gate on [`Self::app_role`]; use this to
    /// explain, label, or route — "your org admin can change this".
    #[serde(rename = "orgRole", skip_serializing_if = "Option::is_none")]
    pub org_role: Option<String>,
    /// The org teams the caller belongs to, name-sorted, scoped to this app's
    /// org. Empty when they belong to none, and always present so a function can
    /// `.some(...)` without a null check.
    ///
    /// Teams are how an org grants an app to a group it already recognises, so
    /// they are useful for *shaping* a view (default the Finance team to the
    /// finance tab). They are not a permission: a team only means something on
    /// an app through `app_team_grants`, which is already folded into
    /// [`Self::app_role`].
    pub teams: Vec<CtxTeam>,
    /// Whether a human, the platform or a frontline device invoked this
    /// function.
    pub kind: CtxIdentityKind,
    /// Which device called, when `kind` is `"device"`; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<CtxDevice>,
    /// Where the caller may act — the operating graph's answer, decided from
    /// their assignments before the function runs and applied by the function
    /// through `@oxy-hq/sdk/ops`. A system invocation reaches everywhere; a
    /// lookup failure reaches nowhere, so a blip cannot widen anything.
    /// `internal-docs/operating-graph.md` §3.3.
    pub reach: CtxReach,
    /// The positions the caller holds in the org (Shift lead, Area Manager),
    /// as the operating graph names them: the org's own words for who this is,
    /// resolved by the read that decided [`Self::reach`]. Name-sorted, always
    /// present. Empty for a system invocation (a schedule, a webhook, an
    /// Airway step: nobody is rostered), a frontline device, and a lookup that
    /// failed. A frontline worker's are their roster assignments.
    ///
    /// A fact to read in code, never a platform gate: position names are the
    /// org's to rename.
    pub positions: Vec<CtxPosition>,
}

/// One entry of `ctx.user.positions`: the fields and serialized shape of
/// `oxy_surface_core::operating_graph::reach::Position`, which the runtime
/// cannot name; the surface converts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CtxPosition {
    /// `org_roles.id`.
    pub id: String,
    pub name: String,
    /// `"location"` (held at one place) or `"franchisor"` (across the org).
    pub scope: String,
    /// Where it is held; `null` for an org-wide position.
    #[serde(rename = "locationId")]
    pub location_id: Option<String>,
}

/// `ctx.user.reach`: where the caller may act, as the operating graph decided
/// it (`oxy_surface_core::operating_graph::reach::Reach`, whose fields and
/// serialized shape these are, in its order). The ABI's own copy, because the
/// runtime cannot name the surface core; the surface converts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CtxReach {
    pub everywhere: bool,
    /// Why everywhere, when it is; `None` when scoped or nowhere.
    pub via: Option<&'static str>,
    /// Where the caller is assigned, in id order.
    pub locations: Vec<uuid::Uuid>,
}

/// `ctx.delivery`: which attempt of an event's delivery an invocation is.
/// The fields and serialized shape of
/// `oxy_custom_apps_data::event_store::deliveries::DeliveryInfo`, which the
/// runtime cannot name; the surface converts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CtxDelivery {
    /// 1 for the first attempt.
    pub attempt: i32,
    /// The attempts the queue makes in all: one plus the task's retries.
    pub max_attempts: i32,
    /// `<app slug>/<function>`.
    pub listener: String,
}

/// Result of running a function to completion.
#[derive(Debug, Deserialize)]
pub struct FnResponse {
    #[serde(default = "default_status")]
    pub status: u16,
    #[serde(default)]
    pub body: String,
    /// What the function's own code read that no host call shows.
    #[serde(default, rename = "readFlags")]
    pub read_flags: ReadFlags,
}

/// Whether the run's own code read the clock (`Date`, `performance.now`) or
/// drew a random number (`Math.random`, `crypto`), as `bootstrap.js` counts
/// them. A `readOnly` function's result is then kept for at most a minute, or
/// not at all (`host/read_record`, rule 7).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct ReadFlags {
    #[serde(default)]
    pub clock: bool,
    #[serde(default)]
    pub random: bool,
}

fn default_status() -> u16 {
    200
}

/// Errors surfaced to the route handler as SSE `event: error` frames.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("function threw: {0}")]
    Js(String),
    #[error("function was cancelled")]
    Cancelled,
    #[error("function execution timed out")]
    Timeout,
    /// The isolate breached its heap ceiling and was terminated.
    ///
    /// Before the ceiling existed this case did not surface as an error at all:
    /// V8's own default limit is far above the pod's cgroup limit, so the
    /// kernel OOM killer reached the process first and took down every other
    /// app it was serving. This variant is that failure, made survivable and
    /// attributable to one invocation.
    #[error("function exceeded its memory limit")]
    OutOfMemory,
    /// The isolate used more CPU time than its limit and was terminated.
    ///
    /// A time limit like [`RuntimeError::Timeout`], and recorded with the
    /// `timeout` status for that reason (a new status string would be a wire
    /// change for every reader of `app_function_invocations`); the message is
    /// what tells the two apart on a row, and
    /// `oxy_custom_app_isolates_cpu_terminations_total` counts it.
    #[error("function used more than its {limit_ms} ms of CPU time")]
    CpuLimit { limit_ms: u64 },
    /// No concurrency permit came free within the queue budget.
    ///
    /// The platform declining to start the work, not the function failing. The
    /// caller maps it to the `shed` invocation status, which
    /// [`crate::failure_signal::Failure::of`] treats like a cancellation: no
    /// page, no `error.type`, and no dent in the app's availability. The count
    /// lives in `oxy_custom_app_admission_shed_total`.
    ///
    /// **Not a 503.** The route path answers over SSE
    /// (`mod.rs::sse_response`), so every outcome — success or failure — is a
    /// 200 carrying an event. A shed surfaces as `{"error": "shed", …}` in
    /// that stream; giving it a real status code would mean changing the
    /// response contract for every invocation, not just this one.
    #[error("too many functions are running; try again shortly")]
    Overloaded,
    #[error("internal runtime error: {0}")]
    Internal(String),
    /// The sandbox child the function ran in died without reporting a result:
    /// a signal the parent did not send, or an exit with no `Done`. Recorded
    /// as `error` with `error.type = sandbox_crashed`
    /// (`internal-docs/custom-app-function-sandbox.md` §5). The text says how
    /// it died; the head is `host_error::SANDBOX_CRASHED_HEAD`.
    #[error("the function's sandbox crashed: {0}")]
    SandboxCrashed(String),
    /// The sandbox child broke the protocol and was ended: recorded as `error`
    /// with `error.type = sandbox_protocol`. The head is
    /// `host_error::SANDBOX_PROTOCOL_HEAD`.
    #[error("the function's sandbox broke the protocol: {0}")]
    SandboxProtocol(String),
}

/// Function-scoped row cap for `ctx.query` (design doc §11.5): 10x the UI
/// `MAX_ROWS` cap, since ETL functions legitimately need more rows than a
/// rendered table. Genuinely large scans use `ctx.queryStream` instead.
pub const FUNCTION_MAX_ROWS: usize = 100_000;

/// Row cap for `ctx.queryStream` (design doc §11.5): a higher ceiling than
/// `FUNCTION_MAX_ROWS` for genuinely large scans. The MVP implementation
/// fetches up to this many rows in one shot and yields them to the isolate
/// in client-side batches; a true warehouse-cursor implementation is future
/// work.
pub const FUNCTION_STREAM_MAX_ROWS: usize = 1_000_000;

/// The triggering HTTP request, as the function's `req` argument sees it.
///
/// Bundled rather than passed as three positional parameters: `run` is already
/// at the arity `internal-docs/backend-architecture.md` caps out at.
///
/// `headers` has already been filtered by the caller — the runtime does not
/// re-check it, so anything placed here reaches app code verbatim.
pub struct FnRequest {
    pub method: String,
    pub headers: std::collections::BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl FnRequest {
    /// A request carrying only a body — no real HTTP request behind it. This is
    /// what the schedule / Airway / manual-run paths synthesise, and what a test
    /// exercising handler behaviour rather than request plumbing wants.
    pub fn from_body(body: Vec<u8>) -> Self {
        Self {
            method: "POST".to_string(),
            headers: std::collections::BTreeMap::new(),
            body,
        }
    }
}

/// Outcome of a run:
/// `(status_str, error, body, http_status, host_call, error_kind, read_set)`.
///
/// SEVEN elements; `run_outcome::backend_error` builds this tuple too, so
/// widening it means widening there.
///
/// The fourth element is the status the FUNCTION returned, which used to be
/// dropped here — `run_with_runtime` matched on `Ok(resp)` and kept only
/// `resp.body`, and the SSE framing hardcoded 200. So every rejection a
/// function expressed arrived as a success and clients had to infer it from the
/// body's shape.
///
/// The fifth is the first `ctx.*` call that failed in a way that pages. A
/// handler that catches that failure and answers 2xx looks like a success in
/// every other element, so without it such an invocation never paged.
///
/// The sixth is the typed kind of the text in the second, when the failure has
/// one: what stores `error_kind` on the row and what
/// [`crate::failure_signal::Failure::of`] reads before it reads the text. `None`
/// for every status that is not an `error`, whose kind needs no text.
///
/// The seventh is what a `readOnly` function read (`host::read_record`):
/// `Some` exactly when the function declares `readOnly`, `None` for every
/// other run and for one that never reached the isolate. `pipeline::record`
/// keeps it on `Recorded::read_set`.
pub type RunOutcome = (
    &'static str,
    Option<String>,
    String,
    u16,
    Option<crate::failure_signal::HostCallFailure>,
    Option<crate::host_error::HostErrorKind>,
    Option<oxy_shared::read_plane::ReadSet>,
);

/// Who is running, as far as a write needs to be attributed. Built once per
/// invocation from the run arguments; the host owns it for the isolate's life.
#[derive(Debug, Clone)]
pub struct InvocationIdentity {
    pub invocation_id: uuid::Uuid,
    pub function_name: String,
    /// `route` / `schedule` / `airway` / `manual`.
    pub mode: String,
    pub request_id: Option<uuid::Uuid>,
    pub app_slug: String,
    /// The verified user when a human called the route; `None` on a schedule,
    /// an Airway step or a manual run, which execute as the platform.
    pub user_id: Option<uuid::Uuid>,
    pub user_email: Option<String>,
    /// The sandbox agent token behind the run: the one the request used, or
    /// the one that queued it. Stamped on the run's `app.staging.held` row as
    /// `metadata.token_id`. `None` for every other caller.
    pub credential_token_id: Option<uuid::Uuid>,
}

#[cfg(test)]
mod mail_tests {
    use super::*;

    #[test]
    fn ctx_mail_serializes_as_an_address_and_is_absent_without_one() {
        assert_eq!(
            serde_json::to_value(CtxMail {
                address: "acme--ap@mail.example".into()
            })
            .unwrap(),
            serde_json::json!({ "address": "acme--ap@mail.example" })
        );
    }
}
