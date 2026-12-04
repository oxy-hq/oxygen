//! Turn what Airhouse answered into the page's answer: join each tenant to its
//! workspace, keep only what the caller may see, and total it. Pure, so every
//! rule here is tested without an Airhouse or a database.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ::airhouse::stats::data_planes::{AIRHOUSE_DP_STATS_HOSTS_VAR, PodReading, PoolReading};
use ::airhouse::stats::{CompactionEvent, MaintenanceReport, MaintenanceRun, TenantUsage};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::collect::Readings;
use super::compaction;
use super::{
    AirhouseStats, EventRow, Fleet, Owner, PodCounters, PodStats, PoolStats, RunRow, SchemaUsage,
    Source, Sources, TableUsageRow, TenantHealthStats, TenantQueries, TenantStats,
    TenantUsageStats,
};

pub(super) const MAX_SCHEMAS: usize = 8;
pub(super) const MAX_TABLES: usize = 10;
pub(super) const MAX_RUNS: usize = 50;
const MAX_EVENTS: usize = 50;

/// A deployment with no Airhouse: a normal state, said plainly.
pub(super) fn not_configured(now: DateTime<Utc>) -> AirhouseStats {
    let off = || Source::not_configured("Airhouse is not configured on this deployment");
    AirhouseStats {
        generated_at: now.to_rfc3339(),
        configured: false,
        version: None,
        sources: Sources {
            health: off(),
            usage: off(),
            runs: off(),
            events: off(),
            data_planes: off(),
        },
        fleet: Fleet::default(),
        tenants: Vec::new(),
        data_planes: Vec::new(),
        runs: Vec::new(),
        events: Vec::new(),
    }
}

pub(super) fn assemble(
    readings: Readings,
    owners: &HashMap<String, Owner>,
    scope: Option<&[Uuid]>,
    now: DateTime<Utc>,
) -> AirhouseStats {
    let view = View { owners, scope };
    let sources = sources(&readings);
    let queries = tenant_queries(readings.pools.as_deref());
    let mut tenants = tenants(&readings, &view, queries.as_ref());
    tenants.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.tenant_id.cmp(&b.tenant_id)));
    let data_planes = pools(readings.pools.as_deref());
    AirhouseStats {
        generated_at: now.to_rfc3339(),
        configured: true,
        version: readings.version.clone(),
        fleet: fleet(&tenants, &readings, &data_planes, now),
        tenants,
        data_planes,
        runs: runs(readings.runs.as_deref().unwrap_or_default(), &view),
        events: events(readings.events.as_deref().unwrap_or_default(), &view),
        sources,
    }
}

/// Who a tenant belongs to, and whether the caller may see it.
struct View<'a> {
    owners: &'a HashMap<String, Owner>,
    scope: Option<&'a [Uuid]>,
}

impl View<'_> {
    /// A tenant with no workspace in Oxy belongs to no org, so a bounded caller
    /// does not see it: the same direction the fleet read takes for a null org.
    fn visible(&self, tenant: &str) -> bool {
        let Some(orgs) = self.scope else {
            return true;
        };
        self.owners
            .get(tenant)
            .and_then(|o| o.org_id)
            .is_some_and(|org| orgs.contains(&org))
    }

    fn workspace_name(&self, tenant: &str) -> Option<String> {
        self.owners.get(tenant).map(|o| o.workspace_name.clone())
    }
}

fn sources(r: &Readings) -> Sources {
    Sources {
        health: Source::of(&r.health),
        usage: Source::of(&r.usage),
        runs: Source::of(&r.runs),
        events: Source::of(&r.events),
        data_planes: data_planes_source(r.pools.as_deref()),
    }
}

fn data_planes_source(pools: Option<&[PoolReading]>) -> Source {
    let Some(pools) = pools else {
        return Source::not_configured(format!("{AIRHOUSE_DP_STATS_HOSTS_VAR} is not set"));
    };
    let answered = pools
        .iter()
        .filter_map(|p| p.pods.as_ref().ok())
        .flatten()
        .any(|(_, pod)| pod.is_ok());
    if answered {
        Source::ok()
    } else {
        Source::unavailable("no data-plane pod answered")
    }
}

fn tenants(
    r: &Readings,
    view: &View<'_>,
    queries: Option<&BTreeMap<String, TenantQueries>>,
) -> Vec<TenantStats> {
    let health = index(r.health.as_ref().ok().map(|h| h.tenants.as_slice()), |t| {
        &t.tenant
    });
    let usage = index(r.usage.as_ref().ok().map(|u| u.tenants.as_slice()), |t| {
        &t.tenant
    });
    let runs = runs_by_tenant(r.runs.as_deref().unwrap_or_default());
    // A tenant Oxy has a row for and Airhouse does not list is only a finding
    // when Airhouse answered: with both reports down, every tenant is unlisted.
    let airhouse_answered = r.health.is_ok() || r.usage.is_ok();
    let mut ids: BTreeSet<&str> = health.keys().chain(usage.keys()).copied().collect();
    if airhouse_answered {
        ids.extend(view.owners.keys().map(String::as_str));
    }
    ids.into_iter()
        .filter(|id| view.visible(id))
        .map(|id| {
            let report = health.get(id).copied();
            let backlog = report
                .and_then(|t| t.health.as_ref())
                .map(|h| h.backlog_files);
            let owner = view.owners.get(id);
            TenantStats {
                tenant_id: id.to_string(),
                workspace_id: owner.map(|o| o.workspace_id),
                workspace_name: owner.map(|o| o.workspace_name.clone()),
                org_id: owner.and_then(|o| o.org_id),
                org_name: owner.and_then(|o| o.org_name.clone()),
                known_to_airhouse: report.is_some() || usage.contains_key(id),
                health: report.and_then(|t| t.health.as_ref()).map(health_stats),
                health_error: report.and_then(|t| t.error.clone()),
                usage: usage
                    .get(id)
                    .filter(|u| u.error.is_none())
                    .map(|u| usage_stats(u)),
                usage_error: usage.get(id).and_then(|u| u.error.clone()),
                compaction: runs
                    .get(id)
                    .and_then(|runs| compaction::for_tenant(runs, backlog)),
                queries: queries.map(|q| {
                    q.get(id).cloned().unwrap_or(TenantQueries {
                        total: 0,
                        rejected: 0,
                    })
                }),
            }
        })
        .collect()
}

fn index<'a, T>(
    rows: Option<&'a [T]>,
    key: impl Fn(&'a T) -> &'a String,
) -> BTreeMap<&'a str, &'a T> {
    rows.unwrap_or_default()
        .iter()
        .map(|row| (key(row).as_str(), row))
        .collect()
}

/// Each tenant's runs, newest first. RFC 3339 in UTC, as Airhouse writes it,
/// sorts as text.
fn runs_by_tenant(runs: &[MaintenanceRun]) -> BTreeMap<&str, Vec<&MaintenanceRun>> {
    let mut by_tenant: BTreeMap<&str, Vec<&MaintenanceRun>> = BTreeMap::new();
    for run in runs {
        by_tenant.entry(run.tenant.as_str()).or_default().push(run);
    }
    for runs in by_tenant.values_mut() {
        runs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    }
    by_tenant
}

fn health_stats(h: &::airhouse::stats::TenantHealth) -> TenantHealthStats {
    TenantHealthStats {
        tier: h.tier.clone(),
        reasons: h.all_reasons(),
        live_files: h.live_files,
        small_files: h.small_files,
        backlog_files: h.backlog_files,
        unplannable_small_files: h.unplannable_small_files,
        snapshot_depth: h.snapshot_depth,
    }
}

fn usage_stats(u: &TenantUsage) -> TenantUsageStats {
    TenantUsageStats {
        tables: u.tables_total,
        live_files: u.live_files,
        rows: u.rows,
        bytes: u.bytes,
        writes_24h: u.writes_24h,
        tables_upserting: u.tables_upserting,
        last_write_at: u
            .tables
            .iter()
            .filter_map(|t| t.last_write_unix)
            .max()
            .and_then(|secs| DateTime::<Utc>::from_timestamp(secs, 0))
            .map(|at| at.to_rfc3339()),
        schemas: schemas(u),
        top_tables: top_tables(u),
    }
}

/// Which schema is written most: the question "who is writing to this tenant"
/// comes down to, since each writer (an Airway source, the cameras, each
/// custom app) owns its own schema.
fn schemas(u: &TenantUsage) -> Vec<SchemaUsage> {
    let mut by_schema: BTreeMap<&str, SchemaUsage> = BTreeMap::new();
    for t in &u.tables {
        let s = by_schema
            .entry(t.schema_name.as_str())
            .or_insert_with(|| SchemaUsage {
                schema: t.schema_name.clone(),
                tables: 0,
                bytes: 0,
                rows: 0,
                live_files: 0,
                writes_24h: 0,
            });
        s.tables += 1;
        s.bytes += t.bytes;
        s.rows += t.rows;
        s.live_files += t.live_files;
        s.writes_24h += t.snapshots_24h;
    }
    let mut out: Vec<SchemaUsage> = by_schema.into_values().collect();
    out.sort_by(|a, b| (b.writes_24h, b.bytes).cmp(&(a.writes_24h, a.bytes)));
    out.truncate(MAX_SCHEMAS);
    out
}

fn top_tables(u: &TenantUsage) -> Vec<TableUsageRow> {
    let mut tables: Vec<&::airhouse::stats::TableUsage> = u.tables.iter().collect();
    tables.sort_by(|a, b| (b.snapshots_24h, b.bytes).cmp(&(a.snapshots_24h, a.bytes)));
    tables
        .into_iter()
        .take(MAX_TABLES)
        .map(|t| TableUsageRow {
            schema: t.schema_name.clone(),
            table: t.table_name.clone(),
            bytes: t.bytes,
            rows: t.rows,
            live_files: t.live_files,
            writes_24h: t.snapshots_24h,
            upserting: t.delete_files > 0,
        })
        .collect()
}

/// Worst first: a tenant Airhouse could not read, then stalled compaction, then
/// by health tier. An unread tenant leads because nothing is known about it.
fn rank(t: &TenantStats) -> u8 {
    if t.health_error.is_some() || t.usage_error.is_some() || !t.known_to_airhouse {
        return 0;
    }
    if t.compaction.as_ref().is_some_and(|c| c.stalled) {
        return 1;
    }
    match t.health.as_ref().map(|h| h.tier.as_str()) {
        Some("critical") => 2,
        Some("warning") => 3,
        _ => 4,
    }
}

fn fleet(tenants: &[TenantStats], r: &Readings, pools: &[PoolStats], now: DateTime<Utc>) -> Fleet {
    let usage = |f: fn(&TenantUsageStats) -> i64| -> Option<i64> {
        r.usage
            .is_ok()
            .then(|| tenants.iter().filter_map(|t| t.usage.as_ref()).map(f).sum())
    };
    let health = |f: fn(&TenantHealthStats) -> u64| -> Option<u64> {
        r.health.is_ok().then(|| {
            tenants
                .iter()
                .filter_map(|t| t.health.as_ref())
                .map(f)
                .sum()
        })
    };
    Fleet {
        tenants: tenants.len(),
        unread: tenants.iter().filter(|t| rank(t) == 0).count(),
        stalled: r.runs.is_ok().then(|| {
            tenants
                .iter()
                .filter(|t| t.compaction.as_ref().is_some_and(|c| c.stalled))
                .count()
        }),
        tier: r
            .health
            .as_ref()
            .ok()
            .map(|report| worst_tier(tenants, report)),
        bytes: usage(|u| u.bytes),
        rows: usage(|u| u.rows),
        writes_24h: usage(|u| u.writes_24h),
        live_files: health(|h| h.live_files),
        backlog_files: health(|h| h.backlog_files),
        health_age_secs: r
            .health
            .as_ref()
            .ok()
            .filter(|h| h.generated_at_unix > 0)
            .map(|h| (now.timestamp() - h.generated_at_unix as i64).max(0)),
        long_write_lock_waits: long_write_lock_waits(pools),
    }
}

/// The worst tier among the tenants shown. A tenant that could not be read
/// floors it at `warning`, as Airhouse's own report does: an unknown is not
/// healthy.
fn worst_tier(tenants: &[TenantStats], report: &MaintenanceReport) -> String {
    let order = |tier: &str| match tier {
        "critical" => 2,
        "warning" => 1,
        _ => 0,
    };
    let mut worst = tenants
        .iter()
        .filter_map(|t| t.health.as_ref())
        .map(|h| order(&h.tier))
        .max()
        .unwrap_or(0);
    let unread = tenants.iter().any(|t| t.health_error.is_some());
    if unread || (tenants.is_empty() && report.totals_partial) {
        worst = worst.max(1);
    }
    ["healthy", "warning", "critical"][worst].to_string()
}

/// `None` unless at least one pod reported the wait histogram.
fn long_write_lock_waits(pools: &[PoolStats]) -> Option<u64> {
    let waits: Vec<u64> = pools
        .iter()
        .flat_map(|p| &p.pods)
        .filter_map(|pod| pod.counters.as_ref()?.long_write_lock_waits)
        .collect();
    (!waits.is_empty()).then(|| waits.iter().sum())
}

/// Queries per tenant, summed over every pod that reported them. `None` when
/// no pod did, so a deployment without the pods' addresses shows no column of
/// zeros.
fn tenant_queries(pools: Option<&[PoolReading]>) -> Option<BTreeMap<String, TenantQueries>> {
    let metrics: Vec<_> = pools?
        .iter()
        .filter_map(|p| p.pods.as_ref().ok())
        .flatten()
        .filter_map(|(_, pod)| pod.as_ref().ok()?.metrics.as_ref())
        .collect();
    if metrics.is_empty() {
        return None;
    }
    let mut out: BTreeMap<String, TenantQueries> = BTreeMap::new();
    let zero = || TenantQueries {
        total: 0,
        rejected: 0,
    };
    for m in metrics {
        for (tenant, n) in &m.tenant_queries {
            out.entry(tenant.clone()).or_insert_with(zero).total += n;
        }
        for (tenant, n) in &m.tenant_queries_rejected {
            out.entry(tenant.clone()).or_insert_with(zero).rejected += n;
        }
    }
    Some(out)
}

fn pools(pools: Option<&[PoolReading]>) -> Vec<PoolStats> {
    pools
        .unwrap_or_default()
        .iter()
        .map(|p| PoolStats {
            name: p.pool.name.clone(),
            host: p.pool.host.clone(),
            error: p.pods.as_ref().err().cloned(),
            pods: p
                .pods
                .as_ref()
                .map(|pods| {
                    pods.iter()
                        .map(|(addr, pod)| pod_stats(addr, pod))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

fn pod_stats(
    addr: &std::net::SocketAddr,
    pod: &Result<PodReading, ::airhouse::stats::StatsError>,
) -> PodStats {
    PodStats {
        address: addr.to_string(),
        error: pod.as_ref().err().map(ToString::to_string),
        counters: pod.as_ref().ok().map(counters),
    }
}

fn counters(pod: &PodReading) -> PodCounters {
    let s = &pod.stats;
    let m = pod.metrics.clone().unwrap_or_default();
    PodCounters {
        version: s.version.clone(),
        uptime_secs: s.uptime_secs,
        queries_active: s.queries_active,
        queries_total: s.queries_total,
        queries_failed: s.queries_failed,
        queries_timed_out: s.queries_timed_out,
        queries_rejected: s.queries_rejected,
        max_concurrent_queries: s.max_concurrent_queries,
        connections_active: s.connections_active,
        connections_rejected: s.connections_rejected,
        connections_queued: m.connections_queued,
        tenant_connection_refusals: m.tenant_connection_refusals,
        cache_hit_ratio: s.cache_hit_ratio,
        circuit_breaker_state: s.circuit_breaker_state.clone(),
        circuit_breaker_trips: s.circuit_breaker_trips,
        instances_resident: m.instances_resident,
        max_instances: m.max_instances,
        instance_evictions: m.instance_evictions,
        write_lock_waits: m.write_lock_waits.map(|t| t.count),
        long_write_lock_waits: m.write_lock_waits.map(|t| t.over),
        write_lock_holds: m.write_lock_holds.map(|t| t.count),
        long_write_lock_holds: m.write_lock_holds.map(|t| t.over),
    }
}

fn runs(runs: &[MaintenanceRun], view: &View<'_>) -> Vec<RunRow> {
    let mut visible: Vec<&MaintenanceRun> =
        runs.iter().filter(|r| view.visible(&r.tenant)).collect();
    visible.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    visible
        .into_iter()
        .take(MAX_RUNS)
        .map(|r| RunRow {
            tenant_id: r.tenant.clone(),
            workspace_name: view.workspace_name(&r.tenant),
            started_at: r.started_at.clone(),
            duration_ms: r.duration_ms,
            units_planned: r.units_planned,
            units_committed: r.units_committed,
            units_failed: r.units_failed,
            files_eliminated: r.files_eliminated,
            backlog_files_before: r.backlog_files_before,
            backlog_files_after: r.backlog_files_after,
            bytes_reclaimed: r.bytes_reclaimed,
            stop_reason: r.stop_reason.clone(),
            dry_run: r.dry_run,
        })
        .collect()
}

fn events(events: &[CompactionEvent], view: &View<'_>) -> Vec<EventRow> {
    let mut visible: Vec<&CompactionEvent> =
        events.iter().filter(|e| view.visible(&e.tenant)).collect();
    visible.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    visible
        .into_iter()
        .take(MAX_EVENTS)
        .map(|e| EventRow {
            tenant_id: e.tenant.clone(),
            workspace_name: view.workspace_name(&e.tenant),
            table_id: e.table_id,
            detail: e.detail.clone(),
            files: e.file_ids.len(),
            first_seen: e.first_seen.clone(),
            last_seen: e.last_seen.clone(),
            seen_count: e.seen_count,
        })
        .collect()
}
