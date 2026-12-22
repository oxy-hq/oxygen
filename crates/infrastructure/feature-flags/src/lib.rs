//! Backend feature flag system: global switches, per-org targeting and A/B splits.
//!
//! The runtime's domain half, below `oxy-app` and every `api-*` surface: no
//! routes, no `AppState`. Every reader imports it directly: `oxy-app`, the
//! `api-*` surfaces and the `oxy` binary. The HTTP half
//! (`oxy_api_admin::feature_flags`: the staff console's list, patch and
//! evaluate, and the org member's read) is `oxy-api-admin`'s since 2026-11-21.
//!
//! - `registry` — code-declared list of flags, their variants and defaults.
//! - `targeting` — an admin's rules (overrides, split) and their validation.
//! - `evaluate` — pure evaluation: flag state + [`FlagContext`] → variant + reason.
//! - `store` — Sea-ORM helpers for the `feature_flags` table.
//! - `cache` — in-memory cache, preloaded at startup, write-through on
//!   admin PATCH. Exposes `is_enabled(key)` for read-site gating.
//! - `exposure` — split assignments logged for experiment analysis.
//! - `rollout` — rollout gates: `Rollout` flags with a sunset and, for one
//!   release, the environment variable that used to be the gate.
//!
//! Reading a flag: [`is_enabled`] for a global switch, [`is_enabled_for`] or
//! [`variant`] with the org (and person) for anything targeted.
//! `internal-docs/feature-flags.md` is the guide.

pub mod cache;
pub mod evaluate;
pub mod exposure;
pub mod ports;
pub mod registry;
pub mod rollout;
pub mod store;
pub mod targeting;

pub use cache::is_enabled;
pub use evaluate::{Evaluation, FlagContext, Reason};
pub use oxy_shared::feature_flags::{FeatureFlags, FlagScope};

/// The [`FeatureFlags`] port over this crate's cache: the one production
/// implementation, which `oxy-server` wires (`workspace_ports::feature_flags`).
/// Each read is the function a caller used to call directly, so the port
/// changes no answer: [`FlagScope::Global`] is [`is_enabled`],
/// [`FlagScope::Org`] is [`is_enabled_for`] (recording a split's exposure),
/// and a rollout gate is [`rollout::is_on`], its environment override first.
pub struct OxyFeatureFlags;

impl FeatureFlags for OxyFeatureFlags {
    fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
        match scope {
            FlagScope::Global => is_enabled(key),
            FlagScope::Org(org_id) => is_enabled_for(key, &FlagContext::org(org_id)),
        }
    }

    fn rollout_on(&self, flag: &'static str) -> bool {
        match rollout::gate(flag) {
            Some(gate) => rollout::is_on(gate),
            None => is_enabled(flag),
        }
    }
}

/// The process's [`FeatureFlags`]: [`OxyFeatureFlags`], as the `'static`
/// reference every host and state carries.
pub fn port() -> &'static dyn FeatureFlags {
    &OxyFeatureFlags
}

/// The variant `key` serves `ctx`, recording a split assignment as an exposure.
/// A key the registry does not declare reads as off, with [`Reason::Error`].
pub fn evaluate_for(key: &'static str, ctx: &FlagContext) -> Evaluation {
    let (Some(def), Some(eval)) = (registry::get(key), cache::evaluate(key, ctx)) else {
        return Evaluation {
            variant: registry::BOOLEAN[0],
            reason: Reason::Error,
            bucket: None,
        };
    };
    exposure::record(def, &eval, ctx);
    eval
}

/// The variant name `key` serves `ctx`: `"control"`, `"treatment"`, `"on"`…
pub fn variant(key: &'static str, ctx: &FlagContext) -> &'static str {
    evaluate_for(key, ctx).variant
}

/// Whether `key` serves `ctx` anything but its off/control variant.
pub fn is_enabled_for(key: &'static str, ctx: &FlagContext) -> bool {
    let eval = evaluate_for(key, ctx);
    registry::get(key).is_some_and(|def| eval.variant != def.off())
}

/// App events, per org: an Oxy Function's `ctx.events.publish` and
/// `tx.events.publish` put an event in the org's outbox only where this serves
/// `on` (app events design §10, step 2). Read with [`is_enabled_for`] and the
/// publishing app's org; everywhere else a publish is refused `EventsNotEnabled`.
pub use oxy_shared::feature_flags::APP_EVENTS;

/// The OLTP change stream's capture, per org (OLTP change stream design §8,
/// phase 1): a production promote installs capture on the tables an app
/// declares under `oltpChanges`, and removes it from those it no longer
/// declares, only where this serves `on`. Read with [`is_enabled_for`] and
/// the promoting app's org; off, a promote installs nothing and opens no
/// store connection for it.
pub use oxy_shared::feature_flags::OLTP_CHANGES;

/// The react analytics runtime, per org, and its only switch: where this serves
/// `on`, a served analytics chat runs on the react runtime (an agent react
/// cannot serve, with no database or none with a read-only path, stays on the
/// FSM). On by default, so every org runs react unless an admin
/// switches it off (an org override to `off`, or the kill switch for all). An
/// agent's `runtime:` key is read by `oxy test` alone. Read with
/// [`is_enabled_for`] and the workspace's org
/// (`OxyProjectContext::react_runtime_enabled`); off, every chat answers on the
/// FSM, with no pull request needed.
pub use oxy_shared::feature_flags::REACT_RUNTIME;

/// The promote checks gate, per org (`internal-docs/custom-app-sandboxes.md`
/// section 5.9): where this serves `on`, a staging attempt also has `smoke` and
/// `changes`, and the checks an app requires hold a promote to production
/// (`checks_not_passed`, `checks_running`, `changes_not_seen`). Read with
/// [`is_enabled_for`] and the app's org; off, a build is checked as in phase 1
/// and no check holds a move.
pub use oxy_shared::feature_flags::PROMOTE_CHECKS_GATE;

/// Per-user memory for react runs, per org: a served react run reads the
/// requesting user's notes for the workspace and may save new ones in a
/// reflection turn, only where this serves `on` (and [`REACT_RUNTIME`] put
/// the run on react). Read with [`is_enabled_for`] and the workspace's org
/// (`OxyProjectContext::react_memory_enabled`).
pub use oxy_shared::feature_flags::REACT_MEMORY;

/// The Oxy Function read plane, per org: `off`, `observe` or `serve`
/// (`internal-docs/custom-app-function-read-plane.md`). A rollout gate with
/// three variants, so read with [`variant`] and the app's org, not
/// [`is_enabled_for`]: `observe` and `serve` are both "on".
pub use oxy_shared::feature_flags::FN_READ_PLANE;

/// Oxy Functions in a sandboxed child process, per org: `off` or `on`
/// (`internal-docs/custom-app-function-sandbox.md` §6). A rollout gate read
/// through the port with the app's org (`RoutingIsolateEngine`).
pub use oxy_shared::feature_flags::FN_SANDBOX;
pub use oxy_shared::feature_flags::ISOLATION_AGENT;
pub use oxy_shared::feature_flags::ISOLATION_PROBE;

/// Airway runs in an isolated environment, per org
/// (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`, step 4):
/// where this serves `on` for a workspace's org, the airway worker runs that
/// workspace's pipelines in `oxy airway-runner` inside an environment the
/// isolation port grants, and a run that cannot get one fails, retryable,
/// rather than run in the worker's process. Off (the default), runs stay in
/// process. Read with the workspace's org by `oxy-server`'s airway gate alone,
/// so the key lives here rather than in `oxy_shared::feature_flags`.
pub const AIRWAY_SANDBOX: &str = "airway_sandbox";

/// Ask Oxygen in the custom-app shell, per org: where this serves `on`, the
/// shell-context answer carries `ask_enabled: true`, and `OxyShell` (SDK 2.37.0
/// on) draws the top bar's Ask Oxygen button, binds ⌘K / Ctrl+K and mounts the
/// Ask dock for an app whose manifest binds an agent. Off (the default), the
/// shell draws no Ask, as since SDK 2.34.0. Read with [`is_enabled_for`] and the
/// workspace's org by the shell-context handler alone, a surface, so the key
/// lives here rather than in `oxy_shared::feature_flags`.
pub const APP_SHELL_ASK: &str = "app_shell_ask";

/// Kill switches (`internal-docs/feature-flags.md`, "Kill switches"): three
/// per-org flags an operator turns on to stop what is hurting other tenants,
/// with no deploy and no database edit. **On means stopped**, so everything
/// that fails a flag read serves the off variant and keeps serving: a cache
/// not loaded yet, the flag's own switch off, rules this build cannot read.
/// Stop one org with an org override to `on`, everyone with the fallthrough.
///
/// Every Oxy Function invocation, whichever door it came in by (a route call,
/// a schedule, a webhook's queued run, Run now, an Airway step), is refused at
/// the one admission stage for an org this serves `on`: a route call answers
/// `503 FunctionsPaused` with `Retry-After`, a queued run fails with the
/// reason. Read with [`is_enabled_for`] and the app's org.
pub const PAUSE_APP_FUNCTIONS: &str = "pause_app_functions";

/// Kill switch: a custom-app webhook delivery, or an inbound email, to an org
/// this serves `on` is answered `503` with `Retry-After` (a mail delivery is
/// left on its queue, to be retried) once its app is found, before the
/// signing secret is read or anything is stored or queued, so the sender keeps
/// the event and retries it after the switch is off. Production and
/// non-production webhook routes both, and the mail intake. Read with
/// [`is_enabled_for`] and the app's org.
pub const PAUSE_APP_WEBHOOKS: &str = "pause_app_webhooks";

/// Kill switch: every model call that passes the call gate
/// (`agentic_core::llm::LlmCallGate`: an app function's `ctx.llm.complete`, a
/// platform surface) for a workspace of an org this serves `on` is refused
/// `LlmRefusal::Suspended`. Read with [`is_enabled_for`] and the caller's
/// org by the gate's one implementation (`oxy-server`'s `PgLlmCallGate`).
pub const PAUSE_LLM_CALLS: &str = "pause_llm_calls";

#[cfg(test)]
mod port_tests {
    //! The port answers exactly what the functions it wraps answer, so moving
    //! a caller onto it changes no default: an unknown key, an unloaded cache
    //! and a rollout gate's override read as they always did.

    use super::*;

    const UNKNOWN: &str = "no_such_flag_is_registered";

    #[test]
    fn an_unknown_key_reads_off_through_the_port_in_every_scope() {
        let flags = port();
        assert!(registry::get(UNKNOWN).is_none());
        assert!(!flags.enabled(UNKNOWN, FlagScope::Global));
        assert!(!flags.enabled(UNKNOWN, FlagScope::Org(uuid::Uuid::new_v4())));
        assert!(!flags.rollout_on(UNKNOWN));
    }

    #[test]
    fn global_and_org_reads_are_the_direct_functions() {
        let flags = port();
        let org_id = uuid::Uuid::new_v4();
        for key in [
            REACT_RUNTIME,
            REACT_MEMORY,
            APP_EVENTS,
            OLTP_CHANGES,
            APP_SHELL_ASK,
        ] {
            assert_eq!(
                flags.enabled(key, FlagScope::Global),
                is_enabled(key),
                "{key}"
            );
            assert_eq!(
                flags.enabled(key, FlagScope::Org(org_id)),
                is_enabled_for(key, &FlagContext::org(org_id)),
                "{key}"
            );
        }
    }

    /// The defaults the domain callers rely on, as this binary serves them
    /// (it never loads the cache, so the registry default is what serves):
    /// react on, react memory and the shell's Ask off, whatever the scope.
    #[test]
    fn the_registry_defaults_serve_through_the_port() {
        let flags = port();
        let org_id = uuid::Uuid::new_v4();
        for (key, default) in [
            (REACT_RUNTIME, true),
            (REACT_MEMORY, false),
            (APP_SHELL_ASK, false),
        ] {
            let def = registry::get(key).expect("registered");
            assert_eq!(def.default_enabled, default, "{key}");
            assert_eq!(flags.enabled(key, FlagScope::Global), default, "{key}");
            assert_eq!(flags.enabled(key, FlagScope::Org(org_id)), default, "{key}");
        }
    }

    #[test]
    fn a_rollout_gate_reads_its_override_first_and_a_plain_flag_globally() {
        let flags = port();
        for gate in [
            &rollout::COMPILE_REFUSE_FILE_CREDENTIALS,
            &rollout::COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS,
        ] {
            assert_eq!(rollout::gate(gate.flag).expect("a gate").env, gate.env);
            assert_eq!(
                flags.rollout_on(gate.flag),
                rollout::is_on(gate),
                "{}",
                gate.flag
            );
        }
        let classic = rollout::COMPILE_REFUSE_CLASSIC_AGENTS_FLAG;
        assert!(
            rollout::gate(classic).is_none(),
            "born as a flag, no override"
        );
        assert_eq!(flags.rollout_on(classic), is_enabled(classic));
        assert_eq!(
            flags.enabled(classic, FlagScope::Global),
            is_enabled(classic)
        );
    }
}
