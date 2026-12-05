//! `GET /admin/airhouse/monitor`: the page that opens the console. Totals over
//! the caller's tenants, what the pods are doing now, a day-by-day storage
//! history, and the list of what is wrong.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{
    self, ActivityBody, Enveloped, EventsBody, HistoryBody, IndexBody, PodBody, Tenant, TenantsBody,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{
    Ctx, NO_API, PodsRead, Reading, Scope, api_of, history_error, pod_label, pods_source,
    read_pods, source_of, upstream_source,
};
use super::findings::{
    ErrorWindow, Facts, Finding, LockFact, PodFact, QUEUE_MINUTES, SourceFact, Stall, TenantFact,
    findings,
};
use super::fleet::{self, FleetTotals};
use super::history::{
    FleetPoint, HISTORY_DAYS, History, MAX_SUMMED_TENANTS, TOO_MANY_TENANTS, fleet_history,
    sum_histories,
};
use super::merge::{MinutePoint, Traffic, merge_series, traffic};

#[derive(Debug, Clone, Serialize)]
pub struct OverviewSources {
    pub(super) fleet: Source,
    pub(super) pods: Source,
    pub(super) history: Source,
}

#[derive(Debug, Clone, Serialize)]
pub struct MinuteSeries {
    pub(super) interval_secs: u64,
    pub(super) points: Vec<MinutePoint>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewPage {
    pub(super) generated_at: String,
    pub(super) configured: bool,
    pub(super) api: Option<&'static str>,
    pub(super) version: Option<String>,
    pub(super) sources: OverviewSources,
    pub(super) fleet: FleetTotals,
    pub(super) traffic: Option<Traffic>,
    pub(super) series: Option<MinuteSeries>,
    pub(super) history: Option<History<FleetPoint>>,
    pub(super) findings: Vec<Finding>,
}

/// A deployment with no Airhouse: a normal state, said plainly.
pub(super) fn not_configured(now: DateTime<Utc>) -> OverviewPage {
    let off = || Source::not_configured("Airhouse is not configured on this deployment");
    OverviewPage {
        generated_at: now.to_rfc3339(),
        configured: false,
        api: None,
        version: None,
        sources: OverviewSources {
            fleet: off(),
            pods: off(),
            history: off(),
        },
        fleet: FleetTotals::default(),
        traffic: None,
        series: None,
        history: None,
        findings: Vec::new(),
    }
}

/// What one pod says: its counters, and who holds its write locks.
pub(super) struct PodOverview {
    pub pod: Enveloped<PodBody>,
    pub activity: Enveloped<ActivityBody>,
}

/// How the history was read. A bounded operator's is a sum of their tenants'.
pub(super) enum HistoryRead {
    Fleet(Result<Enveloped<HistoryBody>, StatsError>),
    Summed(Vec<Result<Enveloped<HistoryBody>, StatsError>>),
    TooManyTenants,
    /// The tenant list it depends on was not read.
    Skipped,
}

pub(super) struct ControlPlane {
    pub tenants: Result<Enveloped<TenantsBody>, StatsError>,
    pub events: Result<Enveloped<EventsBody>, StatsError>,
    pub history: HistoryRead,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    /// `None` when the control plane did not answer its index.
    pub cp: Option<ControlPlane>,
    pub pods: PodsRead<PodOverview>,
}

pub(super) enum Read {
    /// The control plane answered 404 to `GET /api/v1`.
    Legacy,
    V1(Box<Readings>),
}

pub(super) async fn read(ctx: &Ctx, scope: &Scope<'_>) -> Read {
    let index = ctx.cp.v1_index().await;
    if api_of(&index) == Some("legacy") {
        return Read::Legacy;
    }
    let pods = read_pods(&ctx.pools, |pod| async move {
        let (body, activity) = tokio::join!(pod.v1_pod(), pod.v1_activity());
        Reading::of((|| {
            Ok(PodOverview {
                pod: body?,
                activity: activity?,
            })
        })())
    });
    let cp = async {
        match &index {
            Ok(_) => Some(read_control_plane(ctx, scope).await),
            Err(_) => None,
        }
    };
    let (pods, cp) = tokio::join!(pods, cp);
    Read::V1(Box::new(Readings { index, cp, pods }))
}

async fn read_control_plane(ctx: &Ctx, scope: &Scope<'_>) -> ControlPlane {
    let tenants_then_history = async {
        let tenants = ctx.cp.v1_tenants().await;
        let history = read_history(ctx, scope, &tenants).await;
        (tenants, history)
    };
    let ((tenants, history), events) =
        tokio::join!(tenants_then_history, ctx.cp.v1_maintenance_events());
    ControlPlane {
        tenants,
        events,
        history,
    }
}

async fn read_history(
    ctx: &Ctx,
    scope: &Scope<'_>,
    tenants: &Result<Enveloped<TenantsBody>, StatsError>,
) -> HistoryRead {
    if scope.orgs().is_none() {
        return HistoryRead::Fleet(ctx.cp.v1_fleet_history(HISTORY_DAYS).await);
    }
    let Ok(tenants) = tenants else {
        return HistoryRead::Skipped;
    };
    let ids: Vec<String> = tenants
        .body
        .tenants
        .iter()
        .filter(|t| scope.visible(&t.tenant))
        .map(|t| t.tenant.clone())
        .collect();
    if ids.len() > MAX_SUMMED_TENANTS {
        return HistoryRead::TooManyTenants;
    }
    // At most MAX_SUMMED_TENANTS reads, all at once.
    let mut tasks = tokio::task::JoinSet::new();
    for (i, id) in ids.into_iter().enumerate() {
        let cp = ctx.cp.clone();
        tasks.spawn(async move { (i, cp.v1_tenant_history(&id, HISTORY_DAYS).await) });
    }
    let mut reads = Vec::new();
    while let Some(Ok(done)) = tasks.join_next().await {
        reads.push(done);
    }
    reads.sort_by_key(|(i, _)| *i);
    HistoryRead::Summed(reads.into_iter().map(|(_, r)| r).collect())
}

/// The history as the page shows it, and whether it could be read.
pub(super) fn history_result(read: &HistoryRead) -> (Option<History<FleetPoint>>, Source) {
    match read {
        HistoryRead::Fleet(Ok(h)) => (Some(fleet_history(&h.body)), Source::ok()),
        HistoryRead::Fleet(Err(e)) => (None, history_error(e)),
        HistoryRead::Summed(reads) => summed(reads),
        HistoryRead::TooManyTenants => (None, Source::unavailable(TOO_MANY_TENANTS)),
        HistoryRead::Skipped => (
            None,
            Source::unavailable("the tenant list could not be read"),
        ),
    }
}

fn summed(
    reads: &[Result<Enveloped<HistoryBody>, StatsError>],
) -> (Option<History<FleetPoint>>, Source) {
    // A tenant removed between the list read and this one has no history
    // to add; any other failed read leaves the sum incomplete, so no sum.
    let failed = |e: &&StatsError| !v1::is_unknown_tenant(e);
    if let Some(err) = reads.iter().filter_map(|r| r.as_ref().err()).find(failed) {
        return (None, history_error(err));
    }
    let bodies: Vec<&HistoryBody> = reads
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .map(|h| &h.body)
        .collect();
    (Some(sum_histories(&bodies)), Source::ok())
}

/// The overview of an Airhouse with the monitoring API.
pub(super) fn assemble(r: &Readings, scope: &Scope<'_>, now: DateTime<Utc>) -> OverviewPage {
    let api = api_of(&r.index);
    let pods = pods_source(api, &r.pods);
    let answered: Vec<&PodOverview> = r.pods.answered().map(|(_, p)| p).collect();
    let bodies: Vec<&PodBody> = answered.iter().map(|p| &p.pod.body).collect();
    let traffic = traffic(&bodies, r.pods.all().count(), r.pods.unreachable());
    let series: Vec<_> = bodies.iter().map(|b| &b.series).collect();
    let (history, history_src) = match &r.cp {
        Some(cp) => history_result(&cp.history),
        None => (None, cp_down(&r.index)),
    };
    let (fleet_src, totals, tenants, upstream) = control_plane_part(r, scope);
    let mut facts = facts_from_pods(r, scope, traffic.as_ref());
    facts.tenants = tenants.iter().map(|t| tenant_fact(t, scope)).collect();
    facts.sources = source_facts(&fleet_src, &upstream, &pods, &history_src, r);
    OverviewPage {
        generated_at: now.to_rfc3339(),
        configured: true,
        api,
        version: r
            .index
            .as_ref()
            .ok()
            .and_then(|i| i.envelope.version.clone()),
        sources: OverviewSources {
            fleet: fleet_src,
            pods,
            history: history_src,
        },
        fleet: totals,
        series: traffic.as_ref().map(|_| MinuteSeries {
            interval_secs: 60,
            points: merge_series(&series),
        }),
        traffic,
        history,
        findings: findings(&facts),
    }
}

fn cp_down(index: &Result<Enveloped<IndexBody>, StatsError>) -> Source {
    match index {
        Err(e) => Source::unavailable(e.to_string()),
        Ok(_) => Source::ok(),
    }
}

/// The fleet source, totals and the visible tenants, and the upstream's own
/// word on each report behind them.
fn control_plane_part<'a>(
    r: &'a Readings,
    scope: &Scope<'_>,
) -> (
    Source,
    FleetTotals,
    Vec<&'a Tenant>,
    ::airhouse::stats::v1::UpstreamSources,
) {
    let Some(cp) = &r.cp else {
        return (
            cp_down(&r.index),
            FleetTotals::default(),
            Vec::new(),
            Default::default(),
        );
    };
    let Ok(t) = &cp.tenants else {
        return (
            source_of(&cp.tenants),
            FleetTotals::default(),
            Vec::new(),
            Default::default(),
        );
    };
    let tenants: Vec<&Tenant> = t
        .body
        .tenants
        .iter()
        .filter(|t| scope.visible(&t.tenant))
        .collect();
    let events = cp.events.as_ref().ok().map(|e| {
        e.body
            .events
            .iter()
            .filter(|ev| scope.visible(ev.tenant.as_deref().unwrap_or("")))
            .count()
    });
    let totals = fleet::totals(&tenants, &t.body.sources, events);
    (Source::ok(), totals, tenants, t.body.sources.clone())
}

/// What a title calls a tenant: its workspace name when Oxy has one.
fn label_of(scope: &Scope<'_>, tenant: &str) -> String {
    scope
        .names(tenant)
        .workspace_name
        .unwrap_or_else(|| tenant.to_string())
}

fn tenant_fact(t: &Tenant, scope: &Scope<'_>) -> TenantFact {
    TenantFact {
        id: t.tenant.clone(),
        label: label_of(scope, &t.tenant),
        unreadable: t.health_error.clone().or_else(|| t.usage_error.clone()),
        stall: t.maintenance.as_ref().filter(|m| m.stalled).map(|m| Stall {
            last_run_stalled: m.last_stop_reason.eq_ignore_ascii_case("stalled"),
            runs_without_merge: m.runs_without_merge,
            backlog_files: t.compaction.as_ref().map(|c| c.backlog_files),
        }),
        tier: t.tier.clone(),
        reasons: t.reasons.clone(),
    }
}

fn source_facts(
    fleet: &Source,
    upstream: &::airhouse::stats::v1::UpstreamSources,
    pods: &Source,
    history: &Source,
    r: &Readings,
) -> Vec<SourceFact> {
    let events = match &r.cp {
        Some(cp) if cp.events.is_err() => source_of(&cp.events),
        _ => upstream_source(upstream.events.as_ref()),
    };
    let fact = |name: &'static str, source: Source| SourceFact { name, source };
    // Too many tenants to sum is a limit of this page, not a failed read.
    let history_failed = history.reason.as_deref() != Some(TOO_MANY_TENANTS);
    let mut facts = vec![
        fact("fleet", fleet.clone()),
        fact("health", upstream_source(upstream.health.as_ref())),
        fact("usage", upstream_source(upstream.usage.as_ref())),
        fact("runs", upstream_source(upstream.runs.as_ref())),
        fact("events", events),
        fact("pods", pods.clone()),
    ];
    if history_failed {
        facts.push(fact("history", history.clone()));
    }
    facts
}

/// Pod findings, write locks of the caller's tenants, and the error window.
fn facts_from_pods(r: &Readings, scope: &Scope<'_>, traffic: Option<&Traffic>) -> Facts {
    let mut facts = Facts::default();
    for pool in &r.pods.pools {
        for o in &pool.pods {
            match &o.reading {
                Reading::Ok(p) => {
                    facts.pods.push(pod_fact(p, &o.address));
                    facts.locks.extend(lock_facts(p, scope));
                }
                Reading::Failed(e) => facts.pods.push(PodFact {
                    name: o.address.clone(),
                    unreachable: Some(e.clone()),
                    breaker_state: None,
                    connections_active: 0,
                    connections_max: None,
                    queued_recent: Vec::new(),
                }),
                Reading::Older => {}
            }
        }
    }
    facts.window = traffic.map(|t| ErrorWindow {
        queries: t.window_queries,
        bad: t.window_bad,
        minutes: t.window_minutes,
    });
    facts
}

fn pod_fact(p: &PodOverview, address: &str) -> PodFact {
    let points = &p.pod.body.series.points;
    let skip = points.len().saturating_sub(QUEUE_MINUTES);
    PodFact {
        name: pod_label(&p.pod.envelope.pod, address),
        unreachable: None,
        breaker_state: Some(p.pod.body.process.circuit_breaker.state.clone()),
        connections_active: p.pod.body.connections.active,
        connections_max: p.pod.body.connections.max,
        queued_recent: points[skip..].iter().map(|pt| pt.queued_max).collect(),
    }
}

fn lock_facts<'a>(p: &'a PodOverview, scope: &'a Scope<'_>) -> impl Iterator<Item = LockFact> + 'a {
    p.activity
        .body
        .write_locks
        .iter()
        .filter(|l| scope.visible(&l.tenant))
        .map(|l| LockFact {
            tenant: l.tenant.clone(),
            label: label_of(scope, &l.tenant),
            held_ms: l.held_ms,
            user: l.holder.user.clone(),
            in_transaction: l.holder.in_transaction,
            idle: l.holder.idle,
            waiting: l.waiting,
        })
}

/// The overview of an Airhouse without the monitoring API: only the fact. The
/// console shows the earlier page for it, which runs the old reports itself, so
/// running them here as well would scan the control plane twice per refresh.
pub(super) fn legacy(now: DateTime<Utc>) -> OverviewPage {
    let unsupported = || Source::unsupported(NO_API);
    OverviewPage {
        generated_at: now.to_rfc3339(),
        configured: true,
        api: Some("legacy"),
        version: None,
        sources: OverviewSources {
            fleet: unsupported(),
            pods: unsupported(),
            history: unsupported(),
        },
        fleet: FleetTotals::default(),
        traffic: None,
        series: None,
        history: None,
        findings: Vec::new(),
    }
}
