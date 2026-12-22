//! Code-declared feature flag registry.
//!
//! Adding a flag: append a `FlagDef` entry below. Removing a flag: delete
//! the entry; any DB row with that key becomes stale and is filtered out
//! at cache load (see `cache::load_map`). Leave that row in place: a rollback
//! to a build that still declares the flag reads its value back, where a
//! deleted row would read the default. Renaming: treat as remove + add.
//!
//! An A/B test is a flag with its own `variants` (`&["control", "treatment"]`),
//! split by the admin's targeting rules (`super::targeting`). Treat a running
//! split as immutable: changing its variants, salt or unit reshuffles who gets
//! what, so a changed experiment is a new flag.
//!
//! A **rollout gate** is a flag of [`FlagKind::Rollout`]: it switches a change on
//! for one deployment at a time while it is proven, and its end state is the
//! change on and the flag deleted. Every one names a `sunset`; the test below
//! fails once that is within [`SUNSET_MARGIN_DAYS`], so the retirement PR lands
//! before the gate expires. `internal-docs/feature-flags.md`, "Rollout gates and
//! their sunset", says how to retire one.

/// The two variants of an on/off flag. Every flag's first variant is its "off"
/// (or control): what a disabled flag, a missing context or a broken rule serves.
pub const BOOLEAN: &[&str] = &["off", "on"];

/// What a split hashes, so everyone sharing one sees the same variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    /// The org: everyone in an account sees the same variant. The default, since
    /// an account that disagrees with itself is a support ticket, and the org is
    /// what an Oxy outcome is measured on.
    Org,
    /// The person, for a change one person sees alone.
    User,
}

/// Why a flag exists, which decides how long it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagKind {
    /// A product switch or an A/B test: lives as long as the choice does.
    Product,
    /// A temporary gate on a change being rolled out deployment by deployment.
    /// Must name a `sunset`; retired by turning the change on and deleting the
    /// flag (`super::rollout`).
    Rollout,
}

/// A [`FlagKind::Rollout`] flag fails the registry test once today is this
/// close to its sunset, so the retirement PR has time to land.
pub const SUNSET_MARGIN_DAYS: i64 = 14;

pub struct FlagDef {
    pub key: &'static str,
    pub description: &'static str,
    /// The value with no row, and the value while the cache is unloaded. With
    /// `variants` beyond two, `true` reads as `variants[1]`.
    pub default_enabled: bool,
    /// At least two, `variants[0]` the off/control variant. [`BOOLEAN`] for an
    /// on/off flag.
    pub variants: &'static [&'static str],
    /// What a weighted split buckets on.
    pub unit: Unit,
    /// Whether every read site passes the org (`is_enabled_for` / `variant`), so
    /// overrides and splits apply. A flag read only with `is_enabled` has no org to
    /// match, so the admin API refuses rules on it rather than store rules that do
    /// nothing. Turn on in the PR that moves the last read site.
    pub per_org: bool,
    /// Whether the web app may read this flag's evaluated variant
    /// (`GET /orgs/{org_id}/feature-flags`). Off for a server-only switch.
    pub client: bool,
    /// Product switch, or a rollout gate with an end date.
    pub kind: FlagKind,
    /// When a [`FlagKind::Rollout`] flag is to be gone: a date (`2027-01-31`) or
    /// a crate version (`0.6.0`). `None` for a product flag.
    pub sunset: Option<&'static str>,
}

pub static FLAGS: &[FlagDef] = &[
    FlagDef {
        key: super::APP_EVENTS,
        description: "App events for an org: its apps' Oxy Functions may publish typed events \
                      (ctx.events.publish, tx.events.publish) into the org's OLTP outbox. Off, \
                      every publish is refused EventsNotEnabled before anything is written. \
                      Turn it on per org with an org override; the outbox needs the org's \
                      OLTP store provisioned.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // The host reads it with the publishing app's org (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::OLTP_CHANGES,
        description: "OLTP change capture for an org: a production promote installs capture \
                      triggers on the tables an app declares under oltpChanges, so every \
                      committed change to them lands in the org store's oxy_changes.log, and \
                      removes them from tables it no longer declares. Off, a promote installs \
                      and removes nothing and opens no store connection for it. Turn it on \
                      per org with an org override; it needs the org's OLTP store \
                      provisioned.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // A production promote reads it with the app's org (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::REACT_RUNTIME,
        description: "Run served analytics chats, Slack and the Workspace Health probe on \
                      the react runtime. On by default: every org runs react unless it is \
                      switched off here (an org override to off), and an org switched off \
                      stays on the FSM. An agent react cannot serve (no read-only database, \
                      an automation step asking for SQL back) falls back to the FSM either \
                      way. The default applies only where no rules are saved: saved rules \
                      serve their own Everyone-else value. The agent's runtime: key is \
                      ignored here; only oxy test reads it.",
        default_enabled: true,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read by the served chat start with the workspace's org (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::PROMOTE_CHECKS_GATE,
        description: "Promote checks gate for an org: a custom app's promote to production \
                      waits for the staging checks the app requires, unless overridden with \
                      a reason.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read with the app's org wherever checks are queued or a move is decided.
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::REACT_MEMORY,
        description: "Give react runs per-user memory: the user's notes for the workspace in \
                      the prompt, and a reflection turn that may save new ones (one extra \
                      model turn after an answer that took 3+ queries). Needs react_runtime. \
                      Internal and benchmark orgs only.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read by the served react build with the workspace's org (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::APP_SHELL_ASK,
        description: "Ask Oxygen in the custom-app shell for an org: the top bar's Ask \
                      Oxygen button, ⌘K / Ctrl+K and the Ask dock, in an app whose manifest \
                      binds an agent (ask.agent). The shell-context answer carries it as \
                      ask_enabled, so a flip reaches an app on its next load, with no \
                      republish; the app must be built on @oxy-hq/sdk 2.37.0 or later. Off, \
                      the shell draws no Ask, as since SDK 2.34.0. Turn it on per org with an \
                      org override.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read by the shell-context handler with the workspace's org (`FlagScope::Org`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::rollout::COMPILE_REFUSE_FILE_CREDENTIALS_FLAG,
        description: "Fail, instead of warn on, a compile whose config.yml reads a key file \
                      from the repository (BigQuery key_path, Snowflake private-key path) on \
                      a cloud role. The previous revision keeps serving; the replacement is \
                      key_json_var / private_key_var. Check production for workspaces that \
                      still declare a key file before turning this on. Was \
                      OXY_COMPILE_REFUSE_FILE_CREDENTIALS=1, which still overrides this flag \
                      for one release when set.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        per_org: false,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-01-31"),
    },
    FlagDef {
        key: super::rollout::COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS_FLAG,
        description: "Fail, instead of warn on, a compile of an automation that carries a \
                      retired step: export:, cache: or agent_ref: __builder__. The runtime \
                      already ignores the two writes; Demo workspaces seeded before the demo \
                      project dropped its export: blocks still carry them, so check them \
                      first. Was OXY_COMPILE_REFUSE_RETIRED_AUTOMATION_STEPS=1, which still \
                      overrides this flag for one release when set.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        per_org: false,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-01-31"),
    },
    FlagDef {
        key: super::rollout::COMPILE_REFUSE_CLASSIC_AGENTS_FLAG,
        description: "Fail, instead of warn on, a compile that finds a classic *.agent.yml \
                      file or an automation agent_ref naming one (classic-agent \
                      retirement memo, internal-docs/2026-11-09-classic-agent-retirement.md, \
                      phase 2). Each failure names the file and points at `oxy \
                      migrate-agents --dry-run --json`. The previous revision keeps serving, \
                      so a workspace that still holds a classic file stops picking up \
                      changes until it migrates: run the gate census (memo 5.2) first, then \
                      turn this on in dev, staging and production in that order. A new \
                      flag, so it has no environment override.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read by the compile, which has no org context beyond the workspace.
        per_org: false,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-03-31"),
    },
    FlagDef {
        key: super::FN_READ_PLANE,
        description: "The Oxy Function read plane for an org: whether a route call to a \
                      function that declares readOnly and reactive is answered from a cached \
                      result. off: never looked up. observe: looked up and compared with a \
                      fresh run, which is always what answers; the verdict is a metric. \
                      serve: answered from the cache until a relation it read is written. \
                      Writes are announced only while it is not off. Move an org one step at \
                      a time (off, observe, serve, and back), waiting out the flag refresh \
                      between, and from observe to serve once its mismatches are explained \
                      (internal-docs/custom-app-function-read-plane.md).",
        default_enabled: false,
        variants: &["off", "observe", "serve"],
        unit: Unit::Org,
        // Read with the app's org (`variant`).
        per_org: true,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-06-30"),
    },
    FlagDef {
        key: super::FN_SANDBOX,
        description: "Oxy Functions in a sandboxed child process for an org. off: an \
                      invocation runs on an isolate thread of the process that admitted it, \
                      as before. on: it runs in a child process of its own, under seccomp, \
                      Landlock where the kernel has it and its own uid, and every ctx.* call \
                      is still served by the parent. A child that cannot be started falls \
                      back to the isolate thread and is counted. Turn the switch off to send \
                      every org back to the isolate thread within the flag refresh \
                      (internal-docs/custom-app-function-sandbox.md).",
        default_enabled: false,
        variants: &["off", "on"],
        unit: Unit::Org,
        // Read with the app's org (`enabled`, through the port).
        per_org: true,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-09-30"),
    },
    FlagDef {
        key: super::ISOLATION_PROBE,
        description: "The isolation probe for an org's workspaces. on: staff can run the \
                      isolation probe for them: a queued task acquires an isolated \
                      environment through the isolation port, runs a command in it and \
                      records the timings. off: the probe is refused for that org \
                      (internal-docs/isolation-port.md).",
        default_enabled: false,
        variants: &["off", "on"],
        unit: Unit::Org,
        // Read with the workspace's org (`enabled`, through the port).
        per_org: true,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-06-30"),
    },
    FlagDef {
        key: super::ISOLATION_AGENT,
        description: "The isolated agent task for an org's workspaces. on: staff can queue \
                      a task that runs the Claude CLI in an isolated environment whose only \
                      route out is the platform's model proxy (no model key in the guest). \
                      off: it is refused for that org (internal-docs/isolation-port.md).",
        default_enabled: false,
        variants: &["off", "on"],
        unit: Unit::Org,
        // Read with the workspace's org (`enabled`, through the port).
        per_org: true,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-06-30"),
    },
    FlagDef {
        key: super::AIRWAY_SANDBOX,
        description: "Airway runs in an isolated environment for an org's workspaces. on: \
                      the airway worker runs each pipeline in `oxy airway-runner` inside an \
                      environment the isolation port grants, never reused; a run that gets \
                      none fails, retryable, and does not fall back to the worker's process. \
                      A QuickBooks source fails clearly. off: runs stay in the worker's \
                      process (internal-docs/2026-12-16-agent-sandbox-workloads-design.md).",
        default_enabled: false,
        variants: &["off", "on"],
        unit: Unit::Org,
        // Read with the workspace's org (`enabled`, through the port).
        per_org: true,
        client: false,
        kind: FlagKind::Rollout,
        sunset: Some("2027-09-30"),
    },
    FlagDef {
        key: super::PAUSE_APP_FUNCTIONS,
        description: "Kill switch: stop an org's Oxy Functions. On (an org override to on, \
                      or everyone) refuses every invocation of that org's functions at \
                      admission, whatever started it: a route call answers 503 \
                      FunctionsPaused with Retry-After; a queued scheduled, webhook or \
                      Run now run waits, held in the queue within 10 s, and starts when \
                      the switch is off unless staff discard it (one claimed before the \
                      hold fails with the reason). Off, the flag's switch off, or an \
                      unreadable rule: functions run. Reaches every pod within the flag \
                      refresh.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read with the app's org at the admission stage (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::PAUSE_APP_WEBHOOKS,
        description: "Kill switch: stop taking an org's custom-app webhook deliveries and \
                      inbound mail. On (an org override to on, or everyone) answers each \
                      delivery 503 with \
                      Retry-After once its app is found, before the secret is read or a run \
                      is queued, so the sender keeps the event and retries it. Off, the \
                      flag's switch off, or an unreadable rule: deliveries are taken.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read with the app's org by both webhook routes (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
    FlagDef {
        key: super::PAUSE_LLM_CALLS,
        description: "Kill switch: stop an org's model calls that pass the call gate: its \
                      apps' ctx.llm.complete and the platform surfaces (world-model \
                      proxy). On (an org override to on, or everyone) refuses each call \
                      before it reaches a provider. Agent runs do not pass the gate yet. \
                      Off, the flag's switch off, or an unreadable rule: calls run.",
        default_enabled: false,
        variants: BOOLEAN,
        unit: Unit::Org,
        // Read with the caller's org by `PgLlmCallGate::admit` (`is_enabled_for`).
        per_org: true,
        client: false,
        kind: FlagKind::Product,
        sunset: None,
    },
];

pub fn get(key: &str) -> Option<&'static FlagDef> {
    FLAGS.iter().find(|f| f.key == key)
}

pub fn default_for(key: &str) -> bool {
    get(key).map(|f| f.default_enabled).unwrap_or(false)
}

/// A rollout gate's planned end, as [`FlagDef::sunset`] spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sunset {
    Date(chrono::NaiveDate),
    Version((u64, u64, u64)),
}

impl Sunset {
    /// `YYYY-MM-DD`, or `MAJOR.MINOR.PATCH`; anything else is `None`.
    pub fn parse(raw: &str) -> Option<Self> {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
            return Some(Sunset::Date(date));
        }
        let mut parts = raw.split('.').map(|p| p.parse::<u64>().ok());
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(Some(a)), Some(Some(b)), Some(Some(c)), None) => Some(Sunset::Version((a, b, c))),
            _ => None,
        }
    }

    /// Whether the gate should already be gone, given today and this build's
    /// version: a date within [`SUNSET_MARGIN_DAYS`] of today, or a version this
    /// build has reached.
    pub fn is_due(&self, today: chrono::NaiveDate, version: (u64, u64, u64)) -> bool {
        match self {
            Sunset::Date(date) => today + chrono::Duration::days(SUNSET_MARGIN_DAYS) >= *date,
            Sunset::Version(v) => version >= *v,
        }
    }
}

impl FlagDef {
    /// The off/control variant.
    pub fn off(&self) -> &'static str {
        self.variants[0]
    }

    /// The variant a flag that is on, with no rules, serves.
    pub fn on(&self) -> &'static str {
        self.variants[1]
    }

    /// The registry's own spelling of `name`, if the flag declares it.
    pub fn variant(&self, name: &str) -> Option<&'static str> {
        self.variants.iter().copied().find(|v| *v == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_flag_declares_an_off_and_an_on_variant_once() {
        for flag in FLAGS {
            assert!(flag.variants.len() >= 2, "{} needs two variants", flag.key);
            let unique: HashSet<_> = flag.variants.iter().collect();
            assert_eq!(
                unique.len(),
                flag.variants.len(),
                "{} repeats a variant",
                flag.key
            );
        }
    }

    #[test]
    fn kill_switches_are_per_org_server_only_and_serve_by_default() {
        for key in [
            super::super::PAUSE_APP_FUNCTIONS,
            super::super::PAUSE_APP_WEBHOOKS,
            super::super::PAUSE_LLM_CALLS,
        ] {
            let flag = get(key).expect("every kill switch is declared");
            assert!(
                flag.per_org,
                "{key}: one org is stopped with an org override"
            );
            assert!(
                !flag.default_enabled,
                "{key}: on means stopped, so an unloaded cache must serve off"
            );
            assert_eq!(
                flag.off(),
                "off",
                "{key}: off (serving) is what every failure serves"
            );
            assert!(!flag.client, "{key}: server-only");
            assert!(matches!(flag.kind, FlagKind::Product), "{key}: no sunset");
        }
    }

    #[test]
    fn react_runtime_flag_is_registered_per_org_and_on() {
        let flag = get(super::super::REACT_RUNTIME).expect("react_runtime is declared");
        assert_eq!(flag.key, "react_runtime");
        assert!(flag.per_org, "read with the workspace's org");
        assert!(
            flag.default_enabled,
            "react is the default: on for every org not switched off"
        );
        assert!(!flag.client, "server-only");
    }

    #[test]
    fn promote_checks_gate_is_registered_per_org_and_off() {
        let flag = get(super::super::PROMOTE_CHECKS_GATE).expect("the gate is declared");
        assert_eq!(flag.key, "promote_checks_gate");
        assert!(flag.per_org, "read with the app's org");
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(!flag.client, "the console reads it on the app's response");
    }

    #[test]
    fn react_memory_flag_is_registered_per_org_and_off() {
        let flag = get(super::super::REACT_MEMORY).expect("react_memory is declared");
        assert!(flag.per_org, "read with the workspace's org");
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(!flag.client, "server-only");
    }

    #[test]
    fn oltp_changes_flag_is_registered_per_org_and_off() {
        let flag = get(super::super::OLTP_CHANGES).expect("oltp_changes is declared");
        assert_eq!(flag.key, "oltp_changes");
        assert!(flag.per_org, "read with the promoting app's org");
        assert!(
            !flag.default_enabled,
            "off until an org is opted in: off, a promote does what it did before"
        );
        assert!(!flag.client, "server-only");
    }

    #[test]
    fn fn_read_plane_flag_is_a_per_org_rollout_with_three_modes_and_off() {
        let flag = get(super::super::FN_READ_PLANE).expect("fn_read_plane is declared");
        assert_eq!(flag.key, "fn_read_plane");
        assert_eq!(flag.variants, ["off", "observe", "serve"]);
        assert_eq!(flag.off(), "off");
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(flag.per_org, "read with the app's org");
        assert!(!flag.client, "server-only");
        assert!(matches!(flag.kind, FlagKind::Rollout));
    }

    #[test]
    fn fn_sandbox_flag_is_a_per_org_rollout_gate_that_starts_off() {
        let flag = get(super::super::FN_SANDBOX).expect("fn_sandbox is declared");
        assert_eq!(flag.key, "fn_sandbox");
        assert_eq!(flag.variants, ["off", "on"]);
        assert_eq!(flag.off(), "off");
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(flag.per_org, "read with the app's org");
        assert!(!flag.client, "server-only");
        assert!(matches!(flag.kind, FlagKind::Rollout));
        assert!(flag.sunset.is_some(), "a rollout gate names its end");
    }

    #[test]
    fn isolation_probe_flag_is_a_per_org_rollout_gate_that_starts_off() {
        let flag = get(super::super::ISOLATION_PROBE).expect("isolation_probe is declared");
        assert_eq!(flag.key, "isolation_probe");
        assert_eq!(flag.variants, ["off", "on"]);
        assert_eq!(flag.off(), "off");
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(flag.per_org, "read with the workspace's org");
        assert!(!flag.client, "server-only");
        assert!(matches!(flag.kind, FlagKind::Rollout));
        assert!(flag.sunset.is_some(), "a rollout gate names its end");
    }

    #[test]
    fn isolation_agent_flag_is_a_per_org_rollout_gate_that_starts_off() {
        let flag = get(super::super::ISOLATION_AGENT).expect("isolation_agent is declared");
        assert_eq!(flag.key, "isolation_agent");
        assert_eq!(flag.variants, ["off", "on"]);
        assert!(!flag.default_enabled, "off until an org is opted in");
        assert!(flag.per_org, "read with the workspace's org");
        assert!(!flag.client, "server-only");
        assert!(matches!(flag.kind, FlagKind::Rollout));
    }

    #[test]
    fn airway_sandbox_flag_is_a_per_org_rollout_gate_that_starts_off() {
        let flag = get(super::super::AIRWAY_SANDBOX).expect("airway_sandbox is declared");
        assert_eq!(flag.key, "airway_sandbox");
        assert_eq!(flag.variants, ["off", "on"]);
        assert_eq!(flag.off(), "off");
        assert!(
            !flag.default_enabled,
            "runs stay in process until an org is opted in"
        );
        assert!(flag.per_org, "read with the workspace's org");
        assert!(!flag.client, "server-only");
        assert!(matches!(flag.kind, FlagKind::Rollout));
        assert!(flag.sunset.is_some(), "a rollout gate names its end");
    }

    #[test]
    fn app_shell_ask_flag_is_registered_per_org_and_off() {
        let flag = get(super::super::APP_SHELL_ASK).expect("app_shell_ask is declared");
        assert_eq!(flag.key, "app_shell_ask");
        assert!(flag.per_org, "read with the workspace's org");
        assert!(
            !flag.default_enabled,
            "off until an org is opted in: off, the shell draws no Ask, as since SDK 2.34.0"
        );
        assert!(
            !flag.client,
            "the shell reads it on the shell-context answer, not the web app's flag read"
        );
        assert!(matches!(flag.kind, FlagKind::Product));
        assert!(flag.sunset.is_none());
    }

    #[test]
    fn keys_are_unique() {
        let unique: HashSet<_> = FLAGS.iter().map(|f| f.key).collect();
        assert_eq!(unique.len(), FLAGS.len());
    }

    fn crate_version() -> (u64, u64, u64) {
        let mut parts = env!("CARGO_PKG_VERSION")
            .split('.')
            .map(|p| p.parse().unwrap());
        (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        )
    }

    /// A rollout gate that has reached its sunset fails the build, naming the
    /// flag and where the retirement is described.
    #[test]
    fn every_rollout_flag_has_a_sunset_that_has_not_come() {
        let today = chrono::Utc::now().date_naive();
        for flag in FLAGS {
            match flag.kind {
                FlagKind::Product => assert!(
                    flag.sunset.is_none(),
                    "{}: a Product flag has no sunset; make it Rollout if it is one",
                    flag.key
                ),
                FlagKind::Rollout => {
                    let raw = flag.sunset.unwrap_or_else(|| {
                        panic!(
                            "{}: a Rollout flag must name a sunset (a date or a version)",
                            flag.key
                        )
                    });
                    let sunset = Sunset::parse(raw).unwrap_or_else(|| {
                        panic!(
                            "{}: sunset {raw:?} is neither YYYY-MM-DD nor MAJOR.MINOR.PATCH",
                            flag.key
                        )
                    });
                    assert!(
                        !sunset.is_due(today, crate_version()),
                        "the rollout gate `{}` reaches its sunset ({raw}) within {SUNSET_MARGIN_DAYS} days \
                         of today ({today}, build {}). Retire it: turn the change on, delete the FlagDef \
                         and its env override, and update the docs — internal-docs/feature-flags.md, \
                         \"Rollout gates and their sunset\".",
                        flag.key,
                        env!("CARGO_PKG_VERSION")
                    );
                }
            }
        }
    }

    #[test]
    fn a_sunset_is_due_within_the_margin_or_at_the_version() {
        let date = Sunset::parse("2027-01-31").unwrap();
        let day = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert!(!date.is_due(day("2026-12-01"), (0, 0, 0)));
        assert!(
            date.is_due(day("2027-01-20"), (0, 0, 0)),
            "inside the margin"
        );
        assert!(date.is_due(day("2027-03-01"), (0, 0, 0)));
        let version = Sunset::parse("0.6.0").unwrap();
        assert!(!version.is_due(day("2099-01-01"), (0, 5, 200)));
        assert!(version.is_due(day("2000-01-01"), (0, 6, 0)));
        assert_eq!(Sunset::parse("soon"), None);
    }
}
