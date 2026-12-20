//! `GET /admin/airhouse/monitor/tenants/{tenant_id}`: one tenant's page.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{
    self, ActivityBody, Enveloped, Event, FinishedQuery, HistoryBody, IndexBody, PodTenantsBody,
    QueriesBody, QueryKind, Run, RunningStatement, SchemaUsage, StatementOrder, StatementStat,
    StatementsBody, TableUsage, TenantBody,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{
    Ctx, OnPod, PodsRead, Reading, Scope, api_of, history_source, pod_label, pods_source,
    read_pods, source_of,
};
use super::history::{HISTORY_DAYS, History, TenantPoint, tenant_history};
use super::merge::merge_statements;
use super::tenants::{TenantRow, report_source, row, traffic_of, unknown_row};

const MAX_SLOW: usize = 50;
const MAX_TOP: usize = 50;
/// What each pod is asked for. The page keeps [`MAX_SLOW`] and [`MAX_TOP`]
/// after merging.
const PER_POD: u32 = 50;

#[derive(Debug, Clone, Serialize)]
pub struct DetailSources {
    pub(super) fleet: Source,
    pub(super) pods: Source,
    pub(super) history: Source,
    /// Airhouse's own word on each report behind the tenant: why `schemas` and
    /// `tables` (usage), `runs` or `events` may be `null`.
    pub(super) usage: Source,
    pub(super) runs: Source,
    pub(super) events: Source,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantPage {
    pub(super) generated_at: String,
    pub(super) api: Option<&'static str>,
    pub(super) sources: DetailSources,
    pub(super) tenant: TenantRow,
    /// `None` (JSON `null`) is a list Airhouse could not read, which is not
    /// the same as an empty one.
    pub(super) schemas: Option<Vec<SchemaUsage>>,
    pub(super) tables: Option<Vec<TableUsage>>,
    pub(super) runs: Option<Vec<Run>>,
    pub(super) events: Option<Vec<Event>>,
    pub(super) history: Option<History<TenantPoint>>,
    pub(super) running: Vec<OnPod<RunningStatement>>,
    pub(super) slow: Vec<OnPod<FinishedQuery>>,
    pub(super) top: Vec<StatementStat>,
}

/// What one pod says about this tenant.
pub(super) struct PodDetail {
    pub activity: Enveloped<ActivityBody>,
    pub slow: Enveloped<QueriesBody>,
    pub top: Enveloped<StatementsBody>,
    pub tenants: Enveloped<PodTenantsBody>,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    pub tenant: Result<Enveloped<TenantBody>, StatsError>,
    pub history: Result<Enveloped<HistoryBody>, StatsError>,
    pub pods: PodsRead<PodDetail>,
}

pub(super) async fn read(ctx: &Ctx, tenant: &str) -> Readings {
    let id = tenant.to_string();
    let pods = read_pods(&ctx.pools, move |pod| {
        let id = id.clone();
        async move {
            let (activity, slow, top, tenants) = tokio::join!(
                pod.v1_activity(),
                pod.v1_queries(QueryKind::Slow, Some(&id), PER_POD),
                pod.v1_statements(Some(&id), StatementOrder::TotalTime, PER_POD),
                pod.v1_pod_tenants(),
            );
            Reading::of((|| {
                Ok(PodDetail {
                    activity: activity?,
                    slow: slow?,
                    top: top?,
                    tenants: tenants?,
                })
            })())
        }
    });
    let (index, tenant, history, pods) = tokio::join!(
        ctx.cp.v1_index(),
        ctx.cp.v1_tenant(tenant),
        ctx.cp.v1_tenant_history(tenant, HISTORY_DAYS),
        pods,
    );
    Readings {
        index,
        tenant,
        history,
        pods,
    }
}

/// `None` is the 404: the tenant is outside the caller's scope, or neither
/// Airhouse nor Oxy has it.
pub(super) fn assemble(
    r: &Readings,
    id: &str,
    scope: &Scope<'_>,
    now: DateTime<Utc>,
) -> Option<TenantPage> {
    let api = api_of(&r.index);
    let in_oxy = scope.known_tenants().contains(&id);
    let in_airhouse = r.tenant.is_ok();
    if !scope.visible(id) || !(in_airhouse || in_oxy || api.is_none()) {
        return None;
    }
    let names = scope.names(id);
    let lists = (r.pods.answered())
        .map(|(_, d)| d.tenants.body.tenants.as_slice())
        .collect();
    let traffic = traffic_of(lists);
    let (head, parts) = match &r.tenant {
        Ok(t) => (row(&t.body.tenant, names, traffic.as_ref()), Some(&t.body)),
        Err(e) => (unknown_row(names, known_to_airhouse(e)), None),
    };
    let fleet = tenant_source(&r.tenant);
    Some(TenantPage {
        generated_at: now.to_rfc3339(),
        api,
        sources: DetailSources {
            pods: pods_source(api, &r.pods),
            history: history_source(&r.history),
            usage: report_source(&r.tenant, &fleet, |s| s.usage.as_ref()),
            runs: report_source(&r.tenant, &fleet, |s| s.runs.as_ref()),
            events: report_source(&r.tenant, &fleet, |s| s.events.as_ref()),
            fleet,
        },
        tenant: head,
        schemas: parts.and_then(|b| b.schemas.clone()),
        tables: parts.and_then(|b| b.tables.clone()),
        runs: parts.and_then(|b| b.runs.clone()),
        events: parts.and_then(|b| b.events.clone()),
        history: r.history.as_ref().ok().map(|h| tenant_history(&h.body)),
        running: running(&r.pods, id),
        slow: slow(&r.pods, id),
        top: top(&r.pods, id),
    })
}

/// Airhouse answering that it has no such tenant is an answer, not a failed
/// read: the row then says `known_to_airhouse: false`.
fn tenant_source<T>(read: &Result<T, StatsError>) -> Source {
    match read {
        Err(e) if v1::is_unknown_tenant(e) => Source::ok(),
        other => source_of(other),
    }
}

/// `Some(false)` when Airhouse answered that it has no such tenant, `None`
/// when it could not be asked.
fn known_to_airhouse(e: &StatsError) -> Option<bool> {
    v1::is_unknown_tenant(e).then_some(false)
}

/// This tenant's statements, longest running first. The pod's activity is for
/// every tenant, so the filter is here.
pub(super) fn running(pods: &PodsRead<PodDetail>, tenant: &str) -> Vec<OnPod<RunningStatement>> {
    let mut out: Vec<_> = pods
        .answered()
        .flat_map(|(addr, d)| {
            let pod = pod_label(&d.activity.envelope.pod, addr);
            d.activity
                .body
                .statements
                .iter()
                .filter(move |s| s.tenant == tenant)
                .map(move |s| OnPod {
                    pod: pod.clone(),
                    pod_address: Some(addr.to_string()),
                    item: s.clone(),
                })
        })
        .collect();
    out.sort_by(|a, b| b.item.elapsed_ms.cmp(&a.item.elapsed_ms));
    out
}

/// Slowest first.
pub(super) fn slow(pods: &PodsRead<PodDetail>, tenant: &str) -> Vec<OnPod<FinishedQuery>> {
    let mut out: Vec<_> = pods
        .answered()
        .flat_map(|(addr, d)| {
            let pod = pod_label(&d.slow.envelope.pod, addr);
            d.slow
                .body
                .queries
                .iter()
                .filter(move |q| q.tenant == tenant)
                .map(move |q| OnPod {
                    pod: pod.clone(),
                    pod_address: None,
                    item: q.clone(),
                })
        })
        .collect();
    out.sort_by(|a, b| b.item.elapsed_ms.cmp(&a.item.elapsed_ms));
    out.truncate(MAX_SLOW);
    out
}

pub(super) fn top(pods: &PodsRead<PodDetail>, tenant: &str) -> Vec<StatementStat> {
    let rows = pods
        .answered()
        .flat_map(|(_, d)| {
            d.top
                .body
                .statements
                .iter()
                .filter(|s| s.tenant == tenant)
                .cloned()
        })
        .collect();
    merge_statements(rows, MAX_TOP)
}
