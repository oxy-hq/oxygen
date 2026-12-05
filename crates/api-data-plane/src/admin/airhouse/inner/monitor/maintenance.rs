//! `GET /admin/airhouse/monitor/maintenance`: the compaction runs and the file
//! sets the compactor refuses to merge, across tenants.

use ::airhouse::stats::StatsError;
use ::airhouse::stats::v1::{Enveloped, Event, EventsBody, IndexBody, Run, RunsBody};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::super::stats::Source;
use super::common::{Ctx, Named, Scope, api_of, source_of};

/// The most runs Airhouse returns for one request.
const MAX_RUNS: u32 = 500;

#[derive(Debug, Clone, Serialize)]
pub struct MaintenanceSources {
    pub(super) runs: Source,
    pub(super) events: Source,
}

#[derive(Debug, Clone, Serialize)]
pub struct MaintenancePage {
    pub(super) generated_at: String,
    pub(super) api: Option<&'static str>,
    pub(super) sources: MaintenanceSources,
    pub(super) runs: Vec<Named<Run>>,
    pub(super) events: Vec<Named<Event>>,
}

pub(super) struct Readings {
    pub index: Result<Enveloped<IndexBody>, StatsError>,
    pub runs: Result<Enveloped<RunsBody>, StatsError>,
    pub events: Result<Enveloped<EventsBody>, StatsError>,
}

pub(super) async fn read(ctx: &Ctx) -> Readings {
    let (index, runs, events) = tokio::join!(
        ctx.cp.v1_index(),
        ctx.cp.v1_maintenance_runs(MAX_RUNS),
        ctx.cp.v1_maintenance_events(),
    );
    Readings {
        index,
        runs,
        events,
    }
}

/// Runs newest first, events by when they were last seen.
pub(super) fn assemble(r: &Readings, scope: &Scope<'_>, now: DateTime<Utc>) -> MaintenancePage {
    let mut runs = r
        .runs
        .as_ref()
        .map(|b| b.body.runs.clone())
        .unwrap_or_default();
    runs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    let mut events = r
        .events
        .as_ref()
        .map(|b| b.body.events.clone())
        .unwrap_or_default();
    events.sort_by(|a, b| b.last_seen.cmp(&a.last_seen));
    MaintenancePage {
        generated_at: now.to_rfc3339(),
        api: api_of(&r.index),
        sources: MaintenanceSources {
            runs: source_of(&r.runs),
            events: source_of(&r.events),
        },
        runs: scope.name_all(runs, |r| r.tenant.as_deref().unwrap_or("")),
        events: scope.name_all(events, |e| e.tenant.as_deref().unwrap_or("")),
    }
}

pub(super) fn not_configured(now: DateTime<Utc>) -> MaintenancePage {
    let off = || Source::not_configured("Airhouse is not configured on this deployment");
    MaintenancePage {
        generated_at: now.to_rfc3339(),
        api: None,
        sources: MaintenanceSources {
            runs: off(),
            events: off(),
        },
        runs: Vec::new(),
        events: Vec::new(),
    }
}
