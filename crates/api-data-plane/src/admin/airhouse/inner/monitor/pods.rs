//! `GET /admin/airhouse/monitor/pods`: each data-plane pod's own counters.
//! Pod numbers are not tenant data, so scope does not apply.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{Enveloped, IndexBody, PodBody};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{Ctx, PodsRead, Reading, api_of, pod_label, pods_source, read_pods};

#[derive(Debug, Clone, Serialize)]
pub struct PodsSources {
    pub(super) pods: Source,
}

/// One pod's `/api/v1/pod` body with the name and version it gave.
#[derive(Debug, Clone, Serialize)]
pub struct PodView {
    pub(super) name: String,
    pub(super) version: Option<String>,
    #[serde(flatten)]
    pub(super) body: PodBody,
}

#[derive(Debug, Clone, Serialize)]
pub struct PodRow {
    pub(super) address: String,
    pub(super) error: Option<String>,
    pub(super) pod: Option<PodView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolRow {
    pub(super) name: String,
    pub(super) host: String,
    pub(super) error: Option<String>,
    pub(super) pods: Vec<PodRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PodsPage {
    pub(super) generated_at: String,
    pub(super) api: Option<&'static str>,
    pub(super) sources: PodsSources,
    pub(super) pools: Vec<PoolRow>,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    pub pods: PodsRead<Enveloped<PodBody>>,
}

pub(super) async fn read(ctx: &Ctx) -> Readings {
    let pods = read_pods(
        &ctx.pools,
        |pod| async move { Reading::of(pod.v1_pod().await) },
    );
    let (index, pods) = tokio::join!(ctx.cp.v1_index(), pods);
    Readings { index, pods }
}

pub(super) fn assemble(r: &Readings, now: DateTime<Utc>) -> PodsPage {
    let api = api_of(&r.index);
    PodsPage {
        generated_at: now.to_rfc3339(),
        api,
        sources: PodsSources {
            pods: pods_source(api, &r.pods),
        },
        pools: r
            .pods
            .pools
            .iter()
            .map(|p| PoolRow {
                name: p.name.clone(),
                host: p.host.clone(),
                error: p.error.clone(),
                pods: p
                    .pods
                    .iter()
                    .map(|o| PodRow {
                        address: o.address.clone(),
                        error: o.reading.error(),
                        pod: o.reading.ok().map(|b| PodView {
                            name: pod_label(&b.envelope.pod, &o.address),
                            version: b.envelope.version.clone(),
                            body: b.body.clone(),
                        }),
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(super) fn not_configured(now: DateTime<Utc>) -> PodsPage {
    PodsPage {
        generated_at: now.to_rfc3339(),
        api: None,
        sources: PodsSources {
            pods: Source::not_configured("Airhouse is not configured on this deployment"),
        },
        pools: Vec::new(),
    }
}
