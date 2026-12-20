//! What every monitor endpoint shares: the Airhouse to read, who may see which
//! tenant, how a pod read that failed is told apart from one that is too old,
//! and the one rule that names a source.

use std::collections::HashMap;

use ::airhouse::stats::data_planes::{self, AIRHOUSE_DP_STATS_HOSTS_VAR, DataPlanePool, PoolRead};
use ::airhouse::stats::v1::{self, UpstreamSource};
use ::airhouse::stats::{StatsEndpoint, StatsError};
use serde::Serialize;
use uuid::Uuid;

use super::super::stats::{Owner, Source};

pub(super) const OLDER_POD: &str = "older Airhouse, no monitoring API";
/// A tenant Oxy has a row for that Airhouse does not know.
pub(super) const NOT_IN_AIRHOUSE: &str = "Airhouse has no tenant with this id";
pub(super) const NO_API: &str = "this Airhouse predates the monitoring API";

/// The Airhouse this deployment reads: its control plane and its data-plane pools.
pub(super) struct Ctx {
    pub cp: StatsEndpoint,
    pub pools: Vec<DataPlanePool>,
}

impl Ctx {
    /// `None` when the deployment has no Airhouse.
    pub(super) fn from_env() -> Option<Self> {
        let config = ::airhouse::config::AirhouseConfig::cached().as_runtime()?;
        Some(Self {
            cp: StatsEndpoint::new(&config.base_url),
            pools: data_planes::pools_from_env(),
        })
    }
}

/// A tenant row's names. Oxy has a workspace for most tenants, not all.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct Names {
    pub tenant_id: String,
    pub workspace_id: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
}

/// An item of a list, with the names of the tenant it belongs to.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Named<T> {
    #[serde(flatten)]
    pub names: Names,
    #[serde(flatten)]
    pub item: T,
}

/// An item as one pod reported it.
#[derive(Debug, Clone, Serialize)]
pub(super) struct OnPod<T> {
    pub pod: String,
    /// The pod's `ip:port`, which a cancel names so it reaches this pod and
    /// not another. Only rows a cancel applies to carry one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod_address: Option<String>,
    #[serde(flatten)]
    pub item: T,
}

/// Which tenants the caller may see, and what each is called. The one place
/// scope is applied: every list and every total goes through it.
pub(super) struct Scope<'a> {
    owners: &'a HashMap<String, Owner>,
    orgs: Option<&'a [Uuid]>,
}

impl<'a> Scope<'a> {
    /// `orgs` is the orgs a bounded operator may see, `None` for an unbounded one.
    pub(super) fn new(owners: &'a HashMap<String, Owner>, orgs: Option<&'a [Uuid]>) -> Self {
        Self { owners, orgs }
    }

    /// A tenant with no workspace in Oxy belongs to no org: hidden from a
    /// bounded operator, shown to an unbounded one.
    pub(super) fn visible(&self, tenant: &str) -> bool {
        let Some(orgs) = self.orgs else {
            return true;
        };
        self.owners
            .get(tenant)
            .and_then(|o| o.org_id)
            .is_some_and(|org| orgs.contains(&org))
    }

    pub(super) fn names(&self, tenant: &str) -> Names {
        let owner = self.owners.get(tenant);
        Names {
            tenant_id: tenant.to_string(),
            workspace_id: owner.map(|o| o.workspace_id),
            workspace_name: owner.map(|o| o.workspace_name.clone()),
            org_id: owner.and_then(|o| o.org_id),
            org_name: owner.and_then(|o| o.org_name.clone()),
        }
    }

    /// The items of tenants the caller may see.
    pub(super) fn keep<T>(&self, items: Vec<T>, tenant_of: impl Fn(&T) -> &str) -> Vec<T> {
        items
            .into_iter()
            .filter(|item| self.visible(tenant_of(item)))
            .collect()
    }

    pub(super) fn name_all<T>(
        &self,
        items: Vec<T>,
        tenant_of: impl Fn(&T) -> &str,
    ) -> Vec<Named<T>> {
        self.keep(items, &tenant_of)
            .into_iter()
            .map(|item| Named {
                names: self.names(tenant_of(&item)),
                item,
            })
            .collect()
    }

    /// The orgs a bounded operator may see.
    pub(super) fn orgs(&self) -> Option<&'a [Uuid]> {
        self.orgs
    }

    /// Tenants Oxy has a row for, in a stable order.
    pub(super) fn known_tenants(&self) -> Vec<&'a str> {
        let mut ids: Vec<&str> = self
            .owners
            .keys()
            .map(String::as_str)
            .filter(|t| self.visible(t))
            .collect();
        ids.sort_unstable();
        ids
    }
}

/// The source a failed control-plane read becomes: a 404 says this Airhouse
/// has no monitoring API, anything else is a failure to read.
pub(super) fn source_of<T>(read: &Result<T, StatsError>) -> Source {
    match read {
        Ok(_) => Source::ok(),
        Err(e) if v1::is_no_such_route(e) => Source::unsupported(NO_API),
        Err(e) => Source::unavailable(e.to_string()),
    }
}

/// A source named in an Airhouse answer. A source the answer did not name is
/// not a failure.
pub(super) fn upstream_source(source: Option<&UpstreamSource>) -> Source {
    let Some(s) = source else {
        return Source::ok();
    };
    let reason = s.reason.clone().unwrap_or_else(|| s.state.clone());
    match s.state.as_str() {
        "unavailable" => Source::unavailable(reason),
        "disabled" => Source::not_configured("turned off on this Airhouse"),
        _ => Source::ok(),
    }
}

/// The health source, with the age of the report behind it. Airhouse serves
/// an earlier report while it scans again, so this source can be `ok` and
/// old; the age is how the page says so.
pub(super) fn health_source(source: Option<&UpstreamSource>) -> Source {
    let mapped = upstream_source(source);
    if mapped.state != "ok" {
        return mapped;
    }
    mapped.aged(source.and_then(|s| s.age_secs))
}

/// What one pod's read came to.
#[derive(Debug, Clone)]
pub(super) enum Reading<T> {
    Ok(T),
    /// The pod answered 404: a build without the monitoring API.
    Older,
    Failed(String),
}

impl<T> Reading<T> {
    pub(super) fn of(read: Result<T, StatsError>) -> Self {
        match read {
            Ok(v) => Self::Ok(v),
            Err(e) if v1::is_no_such_route(&e) => Self::Older,
            Err(e) => Self::Failed(e.to_string()),
        }
    }

    pub(super) fn ok(&self) -> Option<&T> {
        match self {
            Self::Ok(v) => Some(v),
            _ => None,
        }
    }

    /// Why the pod has no answer, as the page shows it.
    pub(super) fn error(&self) -> Option<String> {
        match self {
            Self::Ok(_) => None,
            Self::Older => Some(OLDER_POD.to_string()),
            Self::Failed(e) => Some(e.clone()),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct PodOutcome<T> {
    pub address: String,
    pub reading: Reading<T>,
}

#[derive(Debug, Clone)]
pub(super) struct PoolOutcome<T> {
    pub name: String,
    pub host: String,
    /// Why the pool's pods could not be found.
    pub error: Option<String>,
    pub pods: Vec<PodOutcome<T>>,
}

/// Every pod of every pool, read. `pools` is empty when the deployment names none.
#[derive(Debug, Clone)]
pub(super) struct PodsRead<T> {
    pub pools: Vec<PoolOutcome<T>>,
}

impl<T> PodsRead<T> {
    pub(super) fn none() -> Self {
        Self { pools: Vec::new() }
    }

    pub(super) fn from_pools(pools: Vec<PoolRead<Reading<T>>>) -> Self {
        let pools = pools
            .into_iter()
            .map(|p| {
                let (error, pods) = match p.pods {
                    Ok(pods) => (None, pods),
                    Err(e) => (Some(e), Vec::new()),
                };
                PoolOutcome {
                    name: p.pool.name,
                    host: p.pool.host,
                    error,
                    pods: pods
                        .into_iter()
                        .map(|(addr, reading)| PodOutcome {
                            address: addr.to_string(),
                            reading,
                        })
                        .collect(),
                }
            })
            .collect();
        Self { pools }
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &PodOutcome<T>> {
        self.pools.iter().flat_map(|p| &p.pods)
    }

    pub(super) fn answered(&self) -> impl Iterator<Item = (&str, &T)> {
        self.all()
            .filter_map(|p| Some((p.address.as_str(), p.reading.ok()?)))
    }

    pub(super) fn unreachable(&self) -> usize {
        self.all()
            .filter(|p| matches!(p.reading, Reading::Failed(_)))
            .count()
    }

    /// Whether the pods answered: `not_configured` when the deployment does not
    /// say where its pods are, `ok` when any answered, `unsupported` when every
    /// one is too old, otherwise `unavailable`.
    pub(super) fn source(&self) -> Source {
        if self.pools.is_empty() {
            return Source::not_configured(format!("{AIRHOUSE_DP_STATS_HOSTS_VAR} is not set"));
        }
        if self.answered().next().is_some() {
            return Source::ok();
        }
        let pods = self.all().count();
        let older = self
            .all()
            .filter(|p| matches!(p.reading, Reading::Older))
            .count();
        if pods > 0 && older == pods {
            return Source::unsupported(OLDER_POD);
        }
        let reason = self
            .pools
            .iter()
            .find_map(|p| p.error.clone())
            .unwrap_or_else(|| "no data-plane pod answered".to_string());
        Source::unavailable(reason)
    }
}

/// Reads every pod of every pool with `read`, all at once and bounded the way
/// the stats read is.
pub(super) async fn read_pods<T, F, Fut>(pools: &[DataPlanePool], read: F) -> PodsRead<T>
where
    T: Send + 'static,
    F: Fn(StatsEndpoint) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = Reading<T>> + Send + 'static,
{
    if pools.is_empty() {
        return PodsRead::none();
    }
    let read_one = move |addr: std::net::SocketAddr| {
        let read = read.clone();
        async move { read(StatsEndpoint::new(format!("http://{addr}"))).await }
    };
    PodsRead::from_pools(data_planes::read_pools_with(pools.to_vec(), read_one).await)
}

/// The name a pod gives itself, or its address.
pub(super) fn pod_label(name: &Option<String>, address: &str) -> String {
    name.clone().unwrap_or_else(|| address.to_string())
}

/// What `GET /api/v1` said: `v1`, `legacy` for an Airhouse that answers 404,
/// `None` when it did not answer.
pub(super) fn api_of<T>(index: &Result<T, StatsError>) -> Option<&'static str> {
    match index {
        Ok(_) => Some("v1"),
        Err(e) if v1::is_no_such_route(e) => Some("legacy"),
        Err(_) => None,
    }
}

/// The pods' source. On a legacy Airhouse it is `unsupported` whether or not
/// the pods are named, since nothing there could be read.
pub(super) fn pods_source<T>(api: Option<&str>, pods: &PodsRead<T>) -> Source {
    if api == Some("legacy") {
        return Source::unsupported(NO_API);
    }
    pods.source()
}

/// The history read as a source: Airhouse says `history_disabled` when its
/// sampler is off, which is a setting and not a failure.
pub(super) fn history_source<T>(read: &Result<T, StatsError>) -> Source {
    match read {
        Ok(_) => Source::ok(),
        Err(e) => history_error(e),
    }
}

pub(super) fn history_error(e: &StatsError) -> Source {
    match e {
        StatsError::Status {
            code: Some(c),
            reason,
            ..
        } if c == "history_disabled" => Source::not_configured(reason.clone()),
        e if v1::is_no_such_route(e) => Source::unsupported(NO_API),
        e if v1::is_unknown_tenant(e) => Source::unavailable(NOT_IN_AIRHOUSE),
        e => Source::unavailable(e.to_string()),
    }
}
