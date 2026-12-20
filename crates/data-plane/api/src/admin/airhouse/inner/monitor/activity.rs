//! `GET /admin/airhouse/monitor/activity`: what the data-plane pods are doing
//! now, what ran slow, what failed, and which statements cost the most.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{
    ActivityBody, Enveloped, FinishedQuery, IndexBody, QueriesBody, QueryKind, RunningStatement,
    StatementOrder, StatementStat, StatementsBody, WriteLock,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{
    Ctx, Named, OnPod, PodsRead, Reading, Scope, api_of, pod_label, pods_source, read_pods,
};
use super::merge::merge_statements;

/// What each pod is asked for, and the most each list keeps after merging.
const PER_POD: u32 = 200;
const MAX_RUNNING: usize = 200;
const MAX_LISTED: usize = 100;

#[derive(Debug, Clone, Serialize)]
pub struct ActivitySources {
    pub(super) pods: Source,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityPage {
    pub(super) generated_at: String,
    pub(super) api: Option<&'static str>,
    pub(super) sources: ActivitySources,
    pub(super) write_locks: Vec<OnPod<Named<WriteLock>>>,
    pub(super) running: Vec<OnPod<Named<RunningStatement>>>,
    pub(super) slow: Vec<OnPod<Named<FinishedQuery>>>,
    pub(super) failed: Vec<OnPod<Named<FinishedQuery>>>,
    pub(super) top: Vec<Named<StatementStat>>,
    pub(super) slow_threshold_ms: Option<u64>,
    pub(super) truncated: bool,
}

pub(super) struct PodActivity {
    pub activity: Enveloped<ActivityBody>,
    pub slow: Enveloped<QueriesBody>,
    pub failed: Enveloped<QueriesBody>,
    pub top: Enveloped<StatementsBody>,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    pub pods: PodsRead<PodActivity>,
}

pub(super) async fn read(ctx: &Ctx) -> Readings {
    let pods = read_pods(&ctx.pools, |pod| async move {
        let (activity, slow, failed, top) = tokio::join!(
            pod.v1_activity(),
            pod.v1_queries(QueryKind::Slow, None, PER_POD),
            pod.v1_queries(QueryKind::Failed, None, PER_POD),
            pod.v1_statements(None, StatementOrder::TotalTime, PER_POD),
        );
        Reading::of((|| {
            Ok(PodActivity {
                activity: activity?,
                slow: slow?,
                failed: failed?,
                top: top?,
            })
        })())
    });
    let (index, pods) = tokio::join!(ctx.cp.v1_index(), pods);
    Readings { index, pods }
}

/// Every item of every pod that answered, tagged with the pod's name.
fn on_pods<T>(
    pods: &PodsRead<PodActivity>,
    scope: &Scope<'_>,
    pick: impl Fn(&PodActivity) -> (&Option<String>, &[T]),
    tenant_of: impl Fn(&T) -> &str + Copy,
) -> Vec<OnPod<Named<T>>>
where
    T: Clone,
{
    let mut out = Vec::new();
    for (addr, d) in pods.answered() {
        let (name, items) = pick(d);
        let pod = pod_label(name, addr);
        for item in scope.keep(items.to_vec(), tenant_of) {
            out.push(OnPod {
                pod: pod.clone(),
                pod_address: Some(addr.to_string()),
                item: Named {
                    names: scope.names(tenant_of(&item)),
                    item,
                },
            });
        }
    }
    out
}

pub(super) fn assemble(r: &Readings, scope: &Scope<'_>, now: DateTime<Utc>) -> ActivityPage {
    let api = api_of(&r.index);
    let mut write_locks = on_pods(
        &r.pods,
        scope,
        |d| (&d.activity.envelope.pod, &d.activity.body.write_locks),
        |l| &l.tenant,
    );
    write_locks.sort_by(|a, b| b.item.item.held_ms.cmp(&a.item.item.held_ms));
    let mut running = on_pods(
        &r.pods,
        scope,
        |d| (&d.activity.envelope.pod, &d.activity.body.statements),
        |s| &s.tenant,
    );
    running.sort_by(|a, b| b.item.item.elapsed_ms.cmp(&a.item.item.elapsed_ms));
    let running_cut = running.len() > MAX_RUNNING;
    running.truncate(MAX_RUNNING);
    let mut slow = on_pods(
        &r.pods,
        scope,
        |d| (&d.slow.envelope.pod, &d.slow.body.queries),
        |q| &q.tenant,
    );
    slow.sort_by(|a, b| b.item.item.elapsed_ms.cmp(&a.item.item.elapsed_ms));
    slow.truncate(MAX_LISTED);
    let mut failed = on_pods(
        &r.pods,
        scope,
        |d| (&d.failed.envelope.pod, &d.failed.body.queries),
        |q| &q.tenant,
    );
    failed.sort_by(|a, b| b.item.item.finished_at.cmp(&a.item.item.finished_at));
    failed.truncate(MAX_LISTED);
    ActivityPage {
        generated_at: now.to_rfc3339(),
        api,
        sources: ActivitySources {
            pods: pods_source(api, &r.pods),
        },
        write_locks,
        running,
        slow,
        failed,
        top: top(&r.pods, scope),
        slow_threshold_ms: r
            .pods
            .answered()
            .filter_map(|(_, d)| d.slow.body.slow_threshold_ms)
            .max(),
        truncated: running_cut || r.pods.answered().any(|(_, d)| d.activity.body.truncated),
    }
}

fn top(pods: &PodsRead<PodActivity>, scope: &Scope<'_>) -> Vec<Named<StatementStat>> {
    let rows = pods
        .answered()
        .flat_map(|(_, d)| d.top.body.statements.clone())
        .collect();
    let merged = merge_statements(
        scope.keep(rows, |s: &StatementStat| s.tenant.as_str()),
        MAX_LISTED,
    );
    scope.name_all(merged, |s| s.tenant.as_str())
}

pub(super) fn not_configured(now: DateTime<Utc>) -> ActivityPage {
    ActivityPage {
        generated_at: now.to_rfc3339(),
        api: None,
        sources: ActivitySources {
            pods: Source::not_configured("Airhouse is not configured on this deployment"),
        },
        write_locks: Vec::new(),
        running: Vec::new(),
        slow: Vec::new(),
        failed: Vec::new(),
        top: Vec::new(),
        slow_threshold_ms: None,
        truncated: false,
    }
}
