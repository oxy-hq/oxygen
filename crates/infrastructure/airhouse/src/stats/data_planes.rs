//! Reading the data-plane pods, which hold the query and connection counters.
//!
//! Oxy talks to the data planes over pgwire through HAProxy and has never
//! needed the pods' own addresses. `AIRHOUSE_DP_STATS_HOSTS` names them, one
//! entry per pool: `serving=<host>:8080,analytics=<host>:8080`, where each host
//! is the pool's headless Service, so it resolves to one address per pod. Unset
//! means the deployment has not said where its pods are, and the page says so.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

use super::prometheus::{self, Sample, Tail};
use super::{ProcessStats, StatsEndpoint, StatsError};

pub const AIRHOUSE_DP_STATS_HOSTS_VAR: &str = "AIRHOUSE_DP_STATS_HOSTS";

/// A headless Service resolves to every pod. More than this is not a pool an
/// admin page should read pod by pod.
pub const MAX_PODS_PER_POOL: usize = 16;

/// A wait or a hold longer than this stalls other writers of the same tenant:
/// a custom-app function gives up after 60 seconds.
pub const LONG_WRITE_LOCK_SECS: f64 = 60.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPlanePool {
    pub name: String,
    /// `host:port` of the pool's pods' HTTP port.
    pub host: String,
}

/// The pools named in `AIRHOUSE_DP_STATS_HOSTS`. Empty when it is unset.
pub fn pools_from_env() -> Vec<DataPlanePool> {
    std::env::var(AIRHOUSE_DP_STATS_HOSTS_VAR)
        .map(|raw| parse_pools(&raw))
        .unwrap_or_default()
}

/// `name=host:port` entries separated by commas. An entry with no name is named
/// after its host.
pub fn parse_pools(raw: &str) -> Vec<DataPlanePool> {
    raw.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.split_once('=') {
            Some((name, host)) => DataPlanePool {
                name: name.trim().to_string(),
                host: host.trim().to_string(),
            },
            None => DataPlanePool {
                name: entry.to_string(),
                host: entry.to_string(),
            },
        })
        .filter(|pool| !pool.host.is_empty())
        .collect()
}

/// Every pod address the pool's host resolves to, in a stable order.
pub async fn pod_addresses(pool: &DataPlanePool) -> Result<Vec<SocketAddr>, String> {
    let resolved = tokio::net::lookup_host(pool.host.as_str())
        .await
        .map_err(|e| format!("could not resolve {}: {e}", pool.host))?;
    let unique: BTreeSet<SocketAddr> = resolved.collect();
    if unique.is_empty() {
        return Err(format!("{} resolves to no address", pool.host));
    }
    Ok(unique.into_iter().take(MAX_PODS_PER_POOL).collect())
}

/// What one pod's `/metrics` adds to its `/api/stats`. A value Airhouse does not
/// export (an older image) is `None`, never zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PodMetrics {
    /// Connections waiting to be accepted. Above zero, health checks are at risk.
    pub connections_queued: Option<u64>,
    /// Tenants refused a connection because their own limit was reached.
    pub tenant_connection_refusals: Option<u64>,
    pub instances_resident: Option<u64>,
    pub max_instances: Option<u64>,
    pub instance_evictions: Option<u64>,
    /// Writes that waited for their tenant's write lock, and how many waited
    /// longer than [`LONG_WRITE_LOCK_SECS`].
    pub write_lock_waits: Option<Tail>,
    /// Times the write lock was held, and how many holds were longer than that.
    pub write_lock_holds: Option<Tail>,
    pub tenant_queries: BTreeMap<String, u64>,
    pub tenant_queries_rejected: BTreeMap<String, u64>,
}

impl PodMetrics {
    pub fn from_text(text: &str) -> Self {
        let samples = prometheus::parse(text);
        let gauge = |name: &str| prometheus::value(&samples, name).map(|v| v as u64);
        Self {
            connections_queued: gauge("airhouse_connections_queued"),
            tenant_connection_refusals: gauge("airhouse_pool_worker_pool_exhausted_total"),
            instances_resident: gauge("airhouse_pool_instances_resident"),
            max_instances: gauge("airhouse_pool_max_instances"),
            instance_evictions: gauge("airhouse_pool_instance_evictions_total"),
            write_lock_waits: long(&samples, "airhouse_write_gate_wait_seconds"),
            write_lock_holds: long(&samples, "airhouse_write_gate_hold_seconds"),
            tenant_queries: per_tenant(&samples, "airhouse_tenant_queries_total"),
            tenant_queries_rejected: per_tenant(&samples, "airhouse_tenant_queries_rejected_total"),
        }
    }
}

fn long(samples: &[Sample], histogram: &str) -> Option<Tail> {
    prometheus::histogram_over(samples, histogram, LONG_WRITE_LOCK_SECS)
}

fn per_tenant(samples: &[Sample], name: &str) -> BTreeMap<String, u64> {
    prometheus::by_label(samples, name, "tenant_id")
        .into_iter()
        .map(|(tenant, v)| (tenant, v as u64))
        .collect()
}

/// One pod's counters. `metrics` is `None` when `/metrics` could not be read;
/// the pod is still up, because `/api/stats` answered.
#[derive(Debug, Clone)]
pub struct PodReading {
    pub stats: ProcessStats,
    pub metrics: Option<PodMetrics>,
}

pub async fn read_pod(addr: SocketAddr) -> Result<PodReading, StatsError> {
    let endpoint = StatsEndpoint::new(format!("http://{addr}"));
    let (stats, metrics) = tokio::join!(endpoint.process_stats(), endpoint.metrics_text());
    Ok(PodReading {
        stats: stats?,
        metrics: metrics.ok().map(|text| PodMetrics::from_text(&text)),
    })
}

/// One pool, read pod by pod. `pods` is the error when the pool's host did not
/// resolve; a pod that did not answer keeps its place with its own error.
#[derive(Debug)]
pub struct PoolRead<T> {
    pub pool: DataPlanePool,
    pub pods: Result<Vec<(SocketAddr, T)>, String>,
}

pub type PoolReading = PoolRead<Result<PodReading, StatsError>>;

/// Read every pod of every pool at once. One slow pod costs its own timeout,
/// not one per pod.
pub async fn read_pools(pools: Vec<DataPlanePool>) -> Vec<PoolReading> {
    read_pools_with(pools, read_pod).await
}

/// [`read_pools`] with the read of one pod chosen by the caller, so each admin
/// page asks its pods for what it needs and keeps the same bounds: every pool
/// and every pod at once, at most [`MAX_PODS_PER_POOL`] pods per pool.
pub async fn read_pools_with<T, F, Fut>(pools: Vec<DataPlanePool>, read: F) -> Vec<PoolRead<T>>
where
    T: Send + 'static,
    F: Fn(SocketAddr) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    let mut tasks = tokio::task::JoinSet::new();
    for (index, pool) in pools.into_iter().enumerate() {
        let read = read.clone();
        tasks.spawn(async move { (index, read_pool(pool, read).await) });
    }
    let mut out = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        // A panicked read drops that pool from the answer; the page then shows
        // fewer pools than are configured, which is the truth.
        if let Ok(entry) = joined {
            out.push(entry);
        }
    }
    out.sort_by_key(|(index, _)| *index);
    out.into_iter().map(|(_, reading)| reading).collect()
}

async fn read_pool<T, F, Fut>(pool: DataPlanePool, read: F) -> PoolRead<T>
where
    T: Send + 'static,
    F: Fn(SocketAddr) -> Fut + Clone + Send + 'static,
    Fut: std::future::Future<Output = T> + Send + 'static,
{
    let addrs = match pod_addresses(&pool).await {
        Ok(addrs) => addrs,
        Err(e) => return PoolRead { pool, pods: Err(e) },
    };
    let mut tasks = tokio::task::JoinSet::new();
    for addr in addrs {
        let read = read.clone();
        tasks.spawn(async move { (addr, read(addr).await) });
    }
    let mut pods = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        if let Ok(entry) = joined {
            pods.push(entry);
        }
    }
    pods.sort_by_key(|(addr, _)| *addr);
    PoolRead {
        pool,
        pods: Ok(pods),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn parses_named_pools_and_skips_blanks() {
        let pools =
            parse_pools(" serving=dp-headless:8080, ,analytics = an-headless:8080,bare:8080 ");
        assert_eq!(
            pools,
            vec![
                DataPlanePool {
                    name: "serving".into(),
                    host: "dp-headless:8080".into()
                },
                DataPlanePool {
                    name: "analytics".into(),
                    host: "an-headless:8080".into()
                },
                DataPlanePool {
                    name: "bare:8080".into(),
                    host: "bare:8080".into()
                },
            ]
        );
        assert!(parse_pools("").is_empty());
    }

    #[tokio::test]
    async fn a_host_that_does_not_resolve_is_an_error_not_an_empty_pool() {
        let pool = DataPlanePool {
            name: "serving".into(),
            host: "no-such-host.invalid:8080".into(),
        };
        let err = pod_addresses(&pool).await.unwrap_err();
        assert!(err.contains("no-such-host.invalid:8080"), "{err}");
    }

    const METRICS: &str = "\
airhouse_connections_queued 2
airhouse_pool_worker_pool_exhausted_total 29
airhouse_pool_instances_resident 3
airhouse_pool_max_instances 3
airhouse_pool_instance_evictions_total 65
airhouse_tenant_queries_total{tenant_id=\"pokehouse\"} 957
airhouse_tenant_queries_rejected_total{tenant_id=\"pokehouse\"} 4
airhouse_write_gate_wait_seconds_bucket{le=\"60\"} 9000
airhouse_write_gate_wait_seconds_bucket{le=\"+Inf\"} 9131
airhouse_write_gate_wait_seconds_count 9131
";

    #[test]
    fn reads_the_values_stats_does_not_carry() {
        let m = PodMetrics::from_text(METRICS);
        assert_eq!(m.connections_queued, Some(2));
        assert_eq!(m.tenant_connection_refusals, Some(29));
        assert_eq!((m.instances_resident, m.max_instances), (Some(3), Some(3)));
        assert_eq!(m.instance_evictions, Some(65));
        assert_eq!(
            m.write_lock_waits,
            Some(Tail {
                count: 9131,
                over: 131
            })
        );
        assert_eq!(m.tenant_queries.get("pokehouse"), Some(&957));
        assert_eq!(m.tenant_queries_rejected.get("pokehouse"), Some(&4));
        // The hold histogram is not in this text: an older Airhouse.
        assert_eq!(m.write_lock_holds, None);
    }

    /// A pool whose host is wrong must not hide the pools that answer.
    #[tokio::test]
    async fn pools_are_read_independently_and_keep_their_order() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/stats"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({ "version": "0.1.57", "queries_active": 1 })),
            )
            .mount(&server)
            .await;
        let pools = vec![
            DataPlanePool {
                name: "serving".into(),
                host: "no-such-host.invalid:8080".into(),
            },
            DataPlanePool {
                name: "analytics".into(),
                host: server.address().to_string(),
            },
        ];
        let read = read_pools(pools).await;
        assert_eq!(read[0].pool.name, "serving");
        assert!(read[0].pods.is_err());
        let pods = read[1].pods.as_ref().unwrap();
        assert_eq!(pods.len(), 1);
        assert_eq!(pods[0].1.as_ref().unwrap().stats.queries_active, 1);
    }

    #[tokio::test]
    async fn a_pod_whose_metrics_fail_is_still_read() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/stats"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "version": "0.1.57", "uptime_secs": 3600, "queries_active": 3,
                "connections_active": 48, "connections_rejected": 25,
                "circuit_breaker_state": "closed", "max_concurrent_queries": 48
            })))
            .mount(&server)
            .await;
        let reading = read_pod(*server.address()).await.unwrap();
        assert_eq!(reading.stats.connections_active, 48);
        assert_eq!(reading.stats.connections_rejected, 25);
        assert!(reading.metrics.is_none());
    }
}
