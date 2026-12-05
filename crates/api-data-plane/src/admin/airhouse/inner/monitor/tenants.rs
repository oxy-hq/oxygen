//! `GET /admin/airhouse/monitor/tenants`: every tenant, worst first, with what
//! Airhouse says about its storage and compaction and what the pods say about
//! its traffic.

use std::collections::BTreeMap;

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{
    Enveloped, IndexBody, PodTenant, PodTenantsBody, Storage, Tenant, TenantBody, TenantCompaction,
    TenantMaintenance, TenantsBody, UpstreamSource, UpstreamSources,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{
    Ctx, Names, PodsRead, Reading, Scope, api_of, health_source, pods_source, read_pods, source_of,
    upstream_source,
};
use super::merge::{TenantTraffic, merge_pod_tenants};

#[derive(Debug, Clone, Serialize)]
pub struct TenantRow {
    #[serde(flatten)]
    pub(super) names: Names,
    /// `None` when Airhouse could not be asked, so Oxy cannot tell.
    pub(super) known_to_airhouse: Option<bool>,
    pub(super) status: Option<String>,
    pub(super) tier: Option<String>,
    pub(super) reasons: Vec<String>,
    pub(super) health_error: Option<String>,
    pub(super) usage_error: Option<String>,
    pub(super) storage: Option<Storage>,
    pub(super) writes_24h: Option<i64>,
    pub(super) last_write_at: Option<String>,
    pub(super) compaction: Option<TenantCompaction>,
    pub(super) maintenance: Option<TenantMaintenance>,
    pub(super) traffic: Option<TenantTraffic>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantsSources {
    pub(super) fleet: Source,
    pub(super) pods: Source,
    /// Why the Stored/Rows/Files numbers, the tier and the maintenance columns
    /// may be dashes: Airhouse's own word on each report behind the list.
    pub(super) health: Source,
    pub(super) usage: Source,
    pub(super) runs: Source,
}

/// The most rows one answer carries: the console's cap for a read that returns
/// a whole list. The page polls this and draws every row.
pub(super) const MAX_TENANT_ROWS: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct TenantsPage {
    pub(super) generated_at: String,
    pub(super) api: Option<&'static str>,
    pub(super) sources: TenantsSources,
    /// The caller's tenants before the cap.
    pub(super) total: usize,
    /// `tenants` is the first [`MAX_TENANT_ROWS`] of `total`.
    pub(super) truncated: bool,
    pub(super) tenants: Vec<TenantRow>,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    pub tenants: Result<Enveloped<TenantsBody>, StatsError>,
    pub pods: PodsRead<Enveloped<PodTenantsBody>>,
}

pub(super) async fn read(ctx: &Ctx) -> Readings {
    let pods = read_pods(&ctx.pools, |pod| async move {
        Reading::of(pod.v1_pod_tenants().await)
    });
    let (index, tenants, pods) = tokio::join!(ctx.cp.v1_index(), ctx.cp.v1_tenants(), pods);
    Readings {
        index,
        tenants,
        pods,
    }
}

pub(super) fn assemble(r: &Readings, scope: &Scope<'_>, now: DateTime<Utc>) -> TenantsPage {
    let api = api_of(&r.index);
    let listed: Vec<&Tenant> = match &r.tenants {
        Ok(t) => t
            .body
            .tenants
            .iter()
            .filter(|t| scope.visible(&t.tenant))
            .collect(),
        Err(_) => Vec::new(),
    };
    let traffic = pod_traffic(&r.pods);
    let mut rows: Vec<TenantRow> = listed
        .iter()
        .map(|t| row(t, scope.names(&t.tenant), traffic.as_ref()))
        .collect();
    if r.tenants.is_ok() {
        rows.extend(unlisted(&listed, scope));
    }
    // Airhouse's tenants come worst first and the ones it did not list follow
    // by id, so the cut drops the healthiest listed tenants last of all and the
    // unlisted ones first: a stale Oxy row never pushes a real tenant off the page.
    let total = rows.len();
    rows.truncate(MAX_TENANT_ROWS);
    let fleet = source_of(&r.tenants);
    TenantsPage {
        generated_at: now.to_rfc3339(),
        api,
        sources: TenantsSources {
            fleet: fleet.clone(),
            pods: pods_source(api, &r.pods),
            health: match &r.tenants {
                Ok(t) => health_source(t.body.sources.health.as_ref()),
                Err(_) => fleet.clone(),
            },
            usage: report_source(&r.tenants, &fleet, |s| s.usage.as_ref()),
            runs: report_source(&r.tenants, &fleet, |s| s.runs.as_ref()),
        },
        total,
        truncated: total > MAX_TENANT_ROWS,
        tenants: rows,
    }
}

/// One report behind the list, as Airhouse's answer names it. When the list
/// itself was not read, the report was not either: the list's source repeats.
pub(super) fn report_source<B>(
    read: &Result<Enveloped<B>, StatsError>,
    fleet: &Source,
    pick: impl Fn(&UpstreamSources) -> Option<&UpstreamSource>,
) -> Source
where
    B: HasSources,
{
    match read {
        Ok(t) => upstream_source(pick(t.body.sources())),
        Err(_) => fleet.clone(),
    }
}

/// A body that carries Airhouse's `sources` object.
pub(super) trait HasSources {
    fn sources(&self) -> &UpstreamSources;
}

impl HasSources for TenantsBody {
    fn sources(&self) -> &UpstreamSources {
        &self.sources
    }
}

impl HasSources for TenantBody {
    fn sources(&self) -> &UpstreamSources {
        &self.sources
    }
}

/// Per tenant, over every pod that answered. `None` when none did, so the page
/// shows no traffic rather than a column of zeros.
pub(super) fn pod_traffic(
    pods: &PodsRead<Enveloped<PodTenantsBody>>,
) -> Option<BTreeMap<String, TenantTraffic>> {
    let lists = pods
        .answered()
        .map(|(_, p)| p.body.tenants.as_slice())
        .collect();
    traffic_of(lists)
}

pub(super) fn traffic_of(lists: Vec<&[PodTenant]>) -> Option<BTreeMap<String, TenantTraffic>> {
    (!lists.is_empty()).then(|| merge_pod_tenants(&lists))
}

pub(super) fn row(
    t: &Tenant,
    names: Names,
    traffic: Option<&BTreeMap<String, TenantTraffic>>,
) -> TenantRow {
    TenantRow {
        names,
        known_to_airhouse: Some(true),
        status: t.status.clone(),
        tier: t.tier.clone(),
        reasons: t.reasons.clone(),
        health_error: t.health_error.clone(),
        usage_error: t.usage_error.clone(),
        storage: t.storage.clone(),
        writes_24h: t.writes_24h,
        last_write_at: t.last_write_at.clone(),
        compaction: t.compaction.clone(),
        maintenance: t.maintenance.clone(),
        traffic: traffic.and_then(|m| m.get(&t.tenant).cloned()),
    }
}

/// A tenant Oxy has a row for and Airhouse did not list: shown, with nothing
/// known about it.
pub(super) fn unknown_row(names: Names, known_to_airhouse: Option<bool>) -> TenantRow {
    TenantRow {
        names,
        known_to_airhouse,
        status: None,
        tier: None,
        reasons: Vec::new(),
        health_error: None,
        usage_error: None,
        storage: None,
        writes_24h: None,
        last_write_at: None,
        compaction: None,
        maintenance: None,
        traffic: None,
    }
}

fn unlisted(listed: &[&Tenant], scope: &Scope<'_>) -> Vec<TenantRow> {
    scope
        .known_tenants()
        .into_iter()
        .filter(|id| !listed.iter().any(|t| t.tenant == *id))
        .map(|id| unknown_row(scope.names(id), Some(false)))
        .collect()
}

pub(super) fn not_configured(now: DateTime<Utc>) -> TenantsPage {
    let off = || Source::not_configured("Airhouse is not configured on this deployment");
    TenantsPage {
        generated_at: now.to_rfc3339(),
        api: None,
        sources: TenantsSources {
            fleet: off(),
            pods: off(),
            health: off(),
            usage: off(),
            runs: off(),
        },
        total: 0,
        truncated: false,
        tenants: Vec::new(),
    }
}
