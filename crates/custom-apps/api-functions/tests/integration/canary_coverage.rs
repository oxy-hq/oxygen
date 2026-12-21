//! Coverage: every host op an Oxy Function can make has a platform-canary step, or a
//! reasoned exemption.
//!
//! `HOST_OPS` (`oxy_custom_apps_runtime::env_policy::HostOp::NAMES`) is the closed list of names a host
//! op pages under. The platform canary (`customer-apps/examples/platform-canary`) makes the
//! host calls live apps make, every five minutes on staging and prod, and its
//! `functions/steps.ts` declares per step which ops it makes (`STEP_OPS`); the canary's
//! vitest suite checks each declaration against the calls the step really makes on a fake
//! host. This test closes the loop from the platform's side: a name in `HOST_OPS` that no
//! step declares and no `EXEMPT` entry explains fails here, as does a declared op the host
//! does not have, and a `HostOp` type in `steps.ts` that drifts from `HOST_OPS`.
//!
//! Source scans only, no database, in the style of `shape_zoo_coverage.rs` and over the
//! same helpers (`common::source_scan`): each block is read from `steps.ts` with comments
//! removed, so a commented-out op does not count.

use std::collections::{BTreeMap, BTreeSet};

use oxy_custom_apps_runtime::env_policy::HostOp;

use crate::common::read_repo_file;
use crate::common::source_scan::{Lang, string_literals, strip_comments};

/// Every fixed name a host op pages under: the `name` column of the host-op
/// registry, in registry order. A new op cannot be named without a row.
const HOST_OPS: &[&str] = HostOp::NAMES;

const STEPS_TS: &str = "customer-apps/examples/platform-canary/functions/steps.ts";

const HOLD: &str = "`ctx.tasks.hold` stops every queued run of the calling app environment, the \
     canary's own cron included, until `release`; a step that failed between the two would \
     stop the canary itself. `held` alone proves little without a hold to read. Unblocked by \
     a canary function that holds and releases in one `try`/`finally` with a short \
     `forSeconds` as the backstop, run only from a route call (never queued, so never held).";

const AIRHOUSE: &str = "`ctx.airhouse` writes the app's own schema in the workspace's Airhouse, whose tables \
     come only from `airhouseMigrations` applied at promote (`exec` refuses DDL). The canary \
     manifest declares neither the `airhouse` capability nor a migrations dir, and neither \
     staging nor prod is known to provision Airhouse for the `oxy-canary` org. Unblocked by: \
     provisioning it there, adding `\"airhouse\": { \"enabled\": true }` and a one-table \
     migration to oxy-app.json, then a step that appends one run-tagged row and reads it back.";

const DECISIONS: &str = "`ctx.math` starts a decision run of a `.decision.yml` whose `app:` is \
     the calling app, and the run executes the module the app's build carries. The canary \
     workspace has no decision file and the canary build no `*.decision.ts`, so a start is \
     refused as not found before anything is queued. Unblocked by: committing a one-entity \
     decision and its module to the canary, declaring `\"decisions\": { \"enabled\": true }`, \
     then a step that starts an `evaluate` run and reads it back with `ctx.math.run`.";

const KIOSKS: &str = "`ctx.oxygen.frontline.devices.*` refuses until an owner or admin of the \
     org approves the app under Apps, and then acts on the org's real kiosk devices. The \
     canary app is not approved in the `oxy-canary` org, and approving it is a person's \
     decision. Unblocked by: that approval in staging and prod, then one step that lists, \
     creates a run-named device, re-links it, revokes it and lists again to see it revoked.";

const SOURCE_UPLOADS: &str = "`ctx.oxygen.sourceUploads.report` writes a report into a named \
     pipeline's landing zone, which needs an approval under Apps and an uploadable pipeline \
     (an `.airway.yml` with a file source) in the `oxy-canary` org; it has neither, and a \
     report left in a zone is loaded by the next run. Unblocked by: a canary pipeline whose \
     zone nothing loads, that approval, and a step that uploads one run-tagged CSV.";

const EVENTS: &str = "`ctx.events.publish` and `tx.events.publish` write the org's OLTP \
     outbox, which needs an OLTP store for the `oxy-canary` org and the `app_events` flag on \
     for it; it has neither. Every publish is also delivered to each listener in the org. \
     Unblocked by: provisioning that store, turning `app_events` on for the org, declaring one \
     event in the canary's `events` catalogue and `events.publish`, then a step that publishes \
     it with a run-tagged key (outside and inside `ctx.oltp.tx`) and checks the `eventId`.";

const APPS: &str = "`ctx.apps.call` and `ctx.apps.send` run another app's function in the org, which needs a \
     second canary app with a `callable` function, a `calls` declaration naming it, and the \
     `app_events` flag on for the `oxy-canary` org (a send also needs the org's OLTP store); it \
     has none of them. Unblocked by: publishing that second app, turning `app_events` on, and a \
     step that calls it and checks its answer and `ctx.caller`.";

/// Host ops the canary does not exercise: each with why, and what would unblock it.
const EXEMPT: &[(&str, &str)] = &[
    (
        "email.send",
        "a real SES send every five minutes is a side effect outside the platform, to a \
         mailbox someone has to own (open decision D3 in \
         internal-docs/2026-09-14-custom-app-verification-design.md). Unblocked by that \
         decision and a sink address.",
    ),
    (
        "notify",
        "every call writes an inbox row for real people, and a scheduled canary run has no \
         invoking user to aim it at — production would tell the org's members every five \
         minutes. It also needs an OLTP store for the `oxy-canary` org, which holds the \
         content. Unblocked by: provisioning that store and a dedicated canary member whose \
         inbox absorbs one row per run, then a step that notifies them with an \
         `idempotencyKey` per run and reads the send back.",
    ),
    (
        "semantic.query",
        "needs a semantic model in the canary workspace — a topic with a measure — and the \
         workspace has none, so a call would fail on the missing topic rather than prove the \
         host path. Unblocked by committing a minimal view and topic to the canary workspace \
         and querying one measure.",
    ),
    (
        "airway.run",
        "runs an ELT pipeline: a side effect (a run, its lease, landed tables) that needs an \
         `.airway.yml` and source credentials the canary org has none of. Out of scope for \
         the canary by design.",
    ),
    ("airhouse.query", AIRHOUSE),
    ("airhouse.exec", AIRHOUSE),
    ("airhouse.append", AIRHOUSE),
    (
        "platform.facts",
        "reads ids and counts about every org, and the host answers it only for an app \
         in one of the deployment's internal orgs (OXY_INTERNAL_ORGS). The `oxy-canary` org \
         is not internal and must not be: the gate is the point. Out of scope for the canary \
         by design; the internal accounts app is its live caller.",
    ),
    (
        "llm.complete",
        "a model call every five minutes spends the canary workspace's own key and fails the \
         canary whenever a provider is down, which is not the platform's health. Unblocked \
         by a workspace model the canary may spend on, and a step that asks it one fixed \
         question with a small `maxTokens`.",
    ),
    (
        "tasks.enqueue",
        "queues a run of one of the canary's own functions, which needs a function marked \
         `\"task\": true` and leaves a run behind every five minutes. Unblocked by a canary \
         function that declares it and answers at once, and a step that enqueues it twice \
         with one run-tagged key to see the second deduped.",
    ),
    ("tasks.hold", HOLD),
    ("tasks.release", HOLD),
    ("tasks.held", HOLD),
    ("math.simulate", DECISIONS),
    ("math.optimize", DECISIONS),
    ("math.run", DECISIONS),
    ("math.latestRun", DECISIONS),
    ("math.detail", DECISIONS),
    ("math.liveParameters", DECISIONS),
    ("math.setLiveParameters", DECISIONS),
    ("oxygen.frontline.devices.list", KIOSKS),
    ("oxygen.frontline.devices.create", KIOSKS),
    ("oxygen.frontline.devices.reissueLink", KIOSKS),
    ("oxygen.frontline.devices.revoke", KIOSKS),
    ("oxygen.sourceUploads.report", SOURCE_UPLOADS),
    ("events.publish", EVENTS),
    ("tx.publish", EVENTS),
    ("apps.call", APPS),
    ("apps.send", APPS),
    (
        "events.changes",
        "`ctx.tables.changes` answers only inside a function a table change started, which \
         needs the `app_events` flag on for the org, an OLTP store and an Airhouse table \
         with a function watching it (`on: { table }`); the `oxy-canary` org has none. \
         Unblocked by: provisioning those, a watching function, and a step that appends a \
         run-tagged row and reads the change back.",
    ),
];

#[test]
fn every_host_op_has_a_canary_step_or_a_reasoned_exemption() {
    let steps = step_ops(&steps_ts());
    let declared: BTreeSet<&str> = steps.values().flatten().map(String::as_str).collect();
    let missing: Vec<&str> = HOST_OPS
        .iter()
        .copied()
        .filter(|op| !declared.contains(op) && !EXEMPT.iter().any(|(e, _)| e == op))
        .collect();
    assert!(
        missing.is_empty(),
        "no platform-canary step declares {} host op(s): {}\nAdd a step to {STEPS_TS} that \
         makes the call and list the op in STEP_OPS, or, when the canary cannot make it on \
         staging and prod without a third party or a side effect outside the platform, an \
         EXEMPT entry in canary_coverage.rs saying why and what would unblock it.",
        missing.len(),
        missing.join(", ")
    );
}

#[test]
fn every_op_a_canary_step_declares_is_a_host_op() {
    let steps = step_ops(&steps_ts());
    let bogus: Vec<String> = steps
        .iter()
        .flat_map(|(step, ops)| ops.iter().map(move |op| (step, op)))
        .filter(|(_, op)| !HOST_OPS.contains(&op.as_str()))
        .map(|(step, op)| format!("  `{op}` (declared by {step})"))
        .collect();
    assert!(
        bogus.is_empty(),
        "STEP_OPS in {STEPS_TS} declares {} op(s) the host does not have:\n{}\nThe names \
         are HostOp::NAMES in oxy-custom-apps-runtime env_policy.rs.",
        bogus.len(),
        bogus.join("\n")
    );
}

#[test]
fn the_canary_host_op_type_is_the_hosts_closed_list() {
    let union = host_op_union(&steps_ts());
    let host: BTreeSet<&str> = HOST_OPS.iter().copied().collect();
    let extra: Vec<&str> = union
        .iter()
        .map(String::as_str)
        .filter(|op| !host.contains(op))
        .collect();
    let lacking: Vec<&str> = host
        .iter()
        .copied()
        .filter(|op| !union.contains(*op))
        .collect();
    assert!(
        extra.is_empty() && lacking.is_empty(),
        "`type HostOp` in {STEPS_TS} drifted from HOST_OPS: names the host lacks: [{}]; host \
         ops the type lacks: [{}]",
        extra.join(", "),
        lacking.join(", ")
    );
}

#[test]
fn canary_exemptions_are_still_host_ops_and_still_undeclared() {
    let steps = step_ops(&steps_ts());
    let declared: BTreeSet<&str> = steps.values().flatten().map(String::as_str).collect();
    for (op, why) in EXEMPT {
        assert!(
            HOST_OPS.contains(op),
            "EXEMPT names `{op}`, which is not a host op any more; delete the entry"
        );
        assert!(
            !declared.contains(op),
            "EXEMPT names `{op}`, which a canary step now declares; delete the entry"
        );
        assert!(
            why.contains("Unblocked by") || why.contains("by design"),
            "the exemption for `{op}` says neither what would unblock it nor that it is by design"
        );
    }
}

#[test]
fn every_canary_step_declares_its_ops_and_every_declaration_is_a_step() {
    let src = steps_ts();
    let steps = step_ops(&src);
    let all: BTreeSet<String> = literals(&block(&src, "export const ALL_STEPS", "];"))
        .into_iter()
        .collect();
    assert!(all.len() >= 10, "ALL_STEPS scan found only {all:?}");
    let keys: BTreeSet<String> = steps.keys().cloned().collect();
    assert_eq!(keys, all, "STEP_OPS keys and ALL_STEPS differ");
    for (step, ops) in &steps {
        assert!(!ops.is_empty(), "step {step} declares no host op");
        let unique: BTreeSet<&String> = ops.iter().collect();
        assert_eq!(unique.len(), ops.len(), "step {step} declares an op twice");
    }
}

#[test]
fn canary_scanner_reads_code_not_comments() {
    let fixture = r#"
// export const STEP_OPS: Record<StepName, readonly HostOp[]> = { ghost: ["email.send"] };
export type HostOp =
  | "query" // | "airway.run"
  | "fetch";

export const ALL_STEPS: StepName[] = ["a", "b" /* , "c" */];

export const STEP_OPS: Record<StepName, readonly HostOp[]> = {
  // a: ["ghost.op"],
  a: ["query" /* , "email.send" */],
  b: [
    "fetch", // "org.people"
    "storage.put"
  ]
};
"#;
    let steps = step_ops(fixture);
    let expect = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        steps,
        BTreeMap::from([
            ("a".to_string(), expect(&["query"])),
            ("b".to_string(), expect(&["fetch", "storage.put"])),
        ])
    );
    assert_eq!(
        host_op_union(fixture),
        BTreeSet::from(["query".to_string(), "fetch".to_string()])
    );
    assert_eq!(
        literals(&block(fixture, "export const ALL_STEPS", "];")),
        expect(&["a", "b"])
    );
}

fn steps_ts() -> String {
    read_repo_file(STEPS_TS)
}

fn literals(s: &str) -> Vec<String> {
    string_literals(s, Lang::TypeScript)
}

/// `STEP_OPS` from `src`: each step's declared ops, in declaration order.
fn step_ops(src: &str) -> BTreeMap<String, Vec<String>> {
    let body = block(src, "export const STEP_OPS", "};");
    let entries = &body[body.find('{').expect("STEP_OPS opens with `{`")..];
    let mut out = BTreeMap::new();
    for chunk in entries.split(']') {
        let Some((before, list)) = chunk.split_once('[') else {
            continue;
        };
        let key = before
            .trim()
            .trim_end_matches(':')
            .rsplit(|c: char| c.is_whitespace() || c == ',' || c == '{')
            .next()
            .unwrap_or("")
            .to_string();
        assert!(
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "STEP_OPS entry key {key:?} is not a step name"
        );
        assert!(
            out.insert(key.clone(), literals(list)).is_none(),
            "STEP_OPS lists {key} twice"
        );
    }
    assert!(!out.is_empty(), "STEP_OPS has no entries");
    out
}

/// The `type HostOp = | "…" | "…";` union from `src`.
fn host_op_union(src: &str) -> BTreeSet<String> {
    literals(&block(src, "export type HostOp =", ";"))
        .into_iter()
        .collect()
}

/// The lines of `src` from the one starting with `start` through the first later line
/// ending with `end`, comments removed. Anchored at a line start so a mention of `start`
/// in a comment or a string does not count.
fn block(src: &str, start: &str, end: &str) -> String {
    let mut lines = src.lines();
    let first = lines
        .by_ref()
        .find(|line| line.starts_with(start))
        .unwrap_or_else(|| panic!("no line starts with `{start}`"));
    let mut raw = vec![first];
    if !first.trim_end().ends_with(end) {
        for line in lines {
            raw.push(line);
            if line.trim_end().ends_with(end) {
                break;
            }
        }
    }
    let body = strip_comments(&raw.join("\n"), Lang::TypeScript);
    assert!(
        body.trim_end().ends_with(end),
        "the `{start}` block does not end with `{end}`"
    );
    body
}
