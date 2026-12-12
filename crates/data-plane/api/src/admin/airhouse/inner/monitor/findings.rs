//! What the overview says is wrong right now. One pure function over values
//! that were already read, so every rule is tested without an Airhouse.
//!
//! A source that could not be read is a finding of its own. Leaving it out
//! would read as "nothing is wrong" exactly when nothing could be checked.

use serde::Serialize;

use super::super::stats::Source;

/// A write lock held longer than this stalls the writers behind it: a
/// custom-app function gives up after 60 seconds.
pub(super) const LOCK_HELD_MS: u64 = 60_000;
/// A pod at this share of its connection limit is about to refuse clients.
pub(super) const CONNECTIONS_NEAR_LIMIT: f64 = 0.9;
/// Complete minutes looked at for queued queries, and how many of them must
/// show a queue before it is a finding.
pub(super) const QUEUE_MINUTES: usize = 5;
pub(super) const QUEUE_MINUTES_REQUIRED: usize = 3;
/// Failed and timed-out queries over all queries in the window.
pub(super) const ERROR_RATE_WARN: f64 = 0.02;
pub(super) const ERROR_RATE_DANGER: f64 = 0.10;
/// Fewer queries than this say nothing about a rate.
pub(super) const ERROR_RATE_MIN_QUERIES: u64 = 20;

/// Kinds in the order they sort within one severity.
const KIND_ORDER: [&str; 9] = [
    "tenant_unreadable",
    "compaction_stalled",
    "write_lock_held",
    "pod_unreachable",
    "breaker_open",
    "error_rate_high",
    "connections_near_limit",
    "queries_queued",
    "tier_critical",
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct Target {
    /// `tenant`, `activity`, `pods` or `maintenance`.
    pub page: &'static str,
    pub tenant_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct Finding {
    pub kind: &'static str,
    /// `danger` or `warn`.
    pub severity: &'static str,
    pub title: String,
    pub detail: Option<String>,
    pub target: Target,
}

/// A read, named for the finding that says it failed.
#[derive(Debug, Clone)]
pub(super) struct SourceFact {
    /// `fleet`, `health`, `usage`, `runs`, `events`, `pods` or `history`.
    pub name: &'static str,
    pub source: Source,
}

#[derive(Debug, Clone)]
pub(super) struct TenantFact {
    pub id: String,
    /// What titles call the tenant: its workspace name, else its id.
    pub label: String,
    /// Why Airhouse could not scan the tenant.
    pub unreadable: Option<String>,
    pub stall: Option<Stall>,
    pub tier: Option<String>,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct Stall {
    /// The newest run stopped as "stalled".
    pub last_run_stalled: bool,
    pub runs_without_merge: i64,
    pub backlog_files: Option<i64>,
}

#[derive(Debug, Clone)]
pub(super) struct PodFact {
    pub name: String,
    /// Why the pod did not answer.
    pub unreachable: Option<String>,
    pub breaker_state: Option<String>,
    pub connections_active: u64,
    pub connections_max: Option<u64>,
    /// `queued_max` of its newest complete minutes, oldest first.
    pub queued_recent: Vec<u64>,
}

#[derive(Debug, Clone)]
pub(super) struct LockFact {
    pub tenant: String,
    /// What the title calls the tenant: its workspace name, else its id.
    pub label: String,
    pub held_ms: u64,
    pub user: Option<String>,
    pub in_transaction: bool,
    pub idle: bool,
    pub waiting: u64,
}

/// Queries of the pods' window, summed.
#[derive(Debug, Clone, Copy)]
pub(super) struct ErrorWindow {
    pub queries: u64,
    pub bad: u64,
    pub minutes: u64,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Facts {
    pub sources: Vec<SourceFact>,
    pub tenants: Vec<TenantFact>,
    pub pods: Vec<PodFact>,
    pub locks: Vec<LockFact>,
    pub window: Option<ErrorWindow>,
}

/// Danger before warn, then by kind, then by tenant and title, so two reads of
/// the same state give the same list.
pub(super) fn findings(facts: &Facts) -> Vec<Finding> {
    let mut out = source_findings(&facts.sources);
    out.extend(tenant_findings(&facts.tenants));
    out.extend(facts.locks.iter().filter_map(lock_finding));
    out.extend(facts.pods.iter().flat_map(pod_findings));
    out.extend(facts.window.and_then(error_rate_finding));
    out.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    out
}

fn sort_key(f: &Finding) -> (u8, usize, &str, &str) {
    let severity = u8::from(f.severity != "danger");
    let kind = KIND_ORDER
        .iter()
        .position(|k| *k == f.kind)
        .unwrap_or(KIND_ORDER.len());
    let tenant = f.target.tenant_id.as_deref().unwrap_or("");
    (severity, kind, tenant, f.title.as_str())
}

/// Where a finding points: a page, and the tenant on it when it is about one.
fn at(page: &'static str, tenant_id: Option<&str>) -> Target {
    Target {
        page,
        tenant_id: tenant_id.map(str::to_string),
    }
}

fn finding(
    (kind, severity): (&'static str, &'static str),
    title: String,
    detail: Option<String>,
    target: Target,
) -> Finding {
    Finding {
        kind,
        severity,
        title,
        detail,
        target,
    }
}

fn source_findings(sources: &[SourceFact]) -> Vec<Finding> {
    sources
        .iter()
        .filter(|s| s.source.state == "unavailable")
        .map(|s| {
            let (what, page) = match s.name {
                "pods" => ("the data-plane pods", "pods"),
                "runs" => ("maintenance runs", "maintenance"),
                "events" => ("compaction events", "maintenance"),
                "health" => ("file health", "tenant"),
                "usage" => ("storage usage", "tenant"),
                "history" => ("storage history", "tenant"),
                _ => ("the tenant list", "tenant"),
            };
            finding(
                ("source_unavailable", "warn"),
                format!("Could not read {what}"),
                s.source.reason.clone(),
                at(page, None),
            )
        })
        .collect()
}

/// More tenants at critical tier than this are listed as one finding: on a
/// fleet where most tenants have small files, one line each would push the
/// findings that need action off the screen.
pub(super) const TIER_FINDINGS_LISTED: usize = 3;

fn tenant_findings(tenants: &[TenantFact]) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut at_critical_tier = Vec::new();
    for t in tenants {
        let id = Some(t.id.as_str());
        if let Some(why) = &t.unreadable {
            let title = format!("Airhouse could not read tenant {}", t.label);
            out.push(finding(
                ("tenant_unreadable", "danger"),
                title,
                Some(why.clone()),
                at("tenant", id),
            ));
        } else if let Some(stall) = &t.stall {
            let title = format!("Compaction stalled on {}", t.label);
            out.push(finding(
                ("compaction_stalled", "danger"),
                title,
                Some(stall_detail(stall)),
                at("maintenance", id),
            ));
        } else if t.tier.as_deref() == Some("critical") {
            at_critical_tier.push(t);
        }
    }
    out.extend(tier_findings(&at_critical_tier));
    out
}

/// One finding per tenant at critical tier, or one for all of them past
/// [`TIER_FINDINGS_LISTED`], pointing at the tenant list.
fn tier_findings(tenants: &[&TenantFact]) -> Vec<Finding> {
    if tenants.len() <= TIER_FINDINGS_LISTED {
        return tenants
            .iter()
            .map(|t| {
                finding(
                    ("tier_critical", "warn"),
                    format!("{} is at critical tier", t.label),
                    (!t.reasons.is_empty()).then(|| t.reasons.join("; ")),
                    at("tenant", Some(t.id.as_str())),
                )
            })
            .collect();
    }
    let named: Vec<&str> = tenants
        .iter()
        .take(TIER_FINDINGS_LISTED)
        .map(|t| t.label.as_str())
        .collect();
    let detail = format!(
        "{} and {} more",
        named.join(", "),
        tenants.len() - TIER_FINDINGS_LISTED
    );
    vec![finding(
        ("tier_critical", "warn"),
        format!("{} tenants are at critical tier", tenants.len()),
        Some(detail),
        at("tenant", None),
    )]
}

fn stall_detail(stall: &Stall) -> String {
    if stall.last_run_stalled {
        return "last run stopped as stalled".to_string();
    }
    let waiting = stall
        .backlog_files
        .map(|n| format!(", {n} files waiting"))
        .unwrap_or_default();
    format!(
        "merged nothing in its last {} runs{waiting}",
        stall.runs_without_merge
    )
}

fn lock_finding(lock: &LockFact) -> Option<Finding> {
    if lock.held_ms <= LOCK_HELD_MS {
        return None;
    }
    let severity = if lock.waiting > 0 { "danger" } else { "warn" };
    let who = lock.user.as_deref().unwrap_or("an unknown user");
    let mut parts = Vec::new();
    match (lock.in_transaction, lock.idle) {
        (true, true) => parts.push(format!("idle transaction by {who}")),
        (true, false) => parts.push(format!("transaction by {who}")),
        _ => parts.push(format!("held by {who}")),
    }
    if lock.waiting > 0 {
        let noun = if lock.waiting == 1 {
            "writer"
        } else {
            "writers"
        };
        parts.push(format!("{} {noun} waiting", lock.waiting));
    }
    Some(finding(
        ("write_lock_held", severity),
        format!("{} write lock held {}", lock.label, duration(lock.held_ms)),
        Some(parts.join(", ")),
        at("activity", Some(&lock.tenant)),
    ))
}

/// `250000` is `4m 10s`; under a minute only seconds, over an hour hours and minutes.
pub(super) fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

fn pod_findings(pod: &PodFact) -> Vec<Finding> {
    if let Some(why) = &pod.unreachable {
        let title = format!("Data-plane pod {} did not answer", pod.name);
        return vec![finding(
            ("pod_unreachable", "danger"),
            title,
            Some(why.clone()),
            at("pods", None),
        )];
    }
    let mut out = Vec::new();
    if let Some(state) = pod
        .breaker_state
        .as_deref()
        .filter(|s| !s.eq_ignore_ascii_case("closed"))
    {
        let title = format!("{} circuit breaker is {state}", pod.name);
        out.push(finding(
            ("breaker_open", "danger"),
            title,
            None,
            at("pods", None),
        ));
    }
    if near_limit(pod) {
        let title = format!("{} is near its connection limit", pod.name);
        let detail = format!(
            "{} of {} connections in use",
            pod.connections_active,
            pod.connections_max.unwrap_or(0)
        );
        out.push(finding(
            ("connections_near_limit", "warn"),
            title,
            Some(detail),
            at("pods", None),
        ));
    }
    if queued(pod) {
        let title = format!("{} has queries waiting for a slot", pod.name);
        out.push(finding(
            ("queries_queued", "warn"),
            title,
            None,
            at("pods", None),
        ));
    }
    out
}

fn near_limit(pod: &PodFact) -> bool {
    pod.connections_max.is_some_and(|max| {
        max > 0 && pod.connections_active as f64 >= max as f64 * CONNECTIONS_NEAR_LIMIT
    })
}

fn queued(pod: &PodFact) -> bool {
    let skip = pod.queued_recent.len().saturating_sub(QUEUE_MINUTES);
    pod.queued_recent[skip..].iter().filter(|q| **q > 0).count() >= QUEUE_MINUTES_REQUIRED
}

fn error_rate_finding(w: ErrorWindow) -> Option<Finding> {
    if w.queries < ERROR_RATE_MIN_QUERIES {
        return None;
    }
    let ratio = w.bad as f64 / w.queries as f64;
    let severity = if ratio >= ERROR_RATE_DANGER {
        "danger"
    } else if ratio >= ERROR_RATE_WARN {
        "warn"
    } else {
        return None;
    };
    Some(finding(
        ("error_rate_high", severity),
        format!("{:.1}% of queries are failing", ratio * 100.0),
        Some(format!(
            "{} of {} queries failed or timed out in the last {} minutes",
            w.bad, w.queries, w.minutes
        )),
        at("pods", None),
    ))
}
