//! The first half of a cycle: walk every declared rollup, decide which are
//! stale, and report the ones that are skipped or fresh.

use agentic_core::preagg_event::PreaggEvent;
use oxy_airlayer_compat::RefreshKey;
use oxy_airlayer_compat::preagg::RollupSpec;

use super::Cycle;
use crate::freshness::{evaluate_refresh_key, rollup_refresh_key};
use crate::generation::GenerationSweep;

/// A rollup that has to be rebuilt this cycle.
pub(super) struct StaleWork {
    pub(super) view: oxy_airlayer_compat::View,
    pub(super) rollup: RollupSpec,
    pub(super) current_value: Option<String>,
    pub(super) database_name: String,
}

/// What walking the layer found, and the generation sweep it consulted.
pub(super) struct Scan {
    pub(super) sweep: GenerationSweep,
    pub(super) stale_work: Vec<StaleWork>,
    /// Counts only rollups past both skip gates (configured datasource + has
    /// a refresh_key). The "N of total" outcome therefore excludes skipped
    /// rollups; skip_suffix reports those counts separately.
    pub(super) total_rollups: usize,
    pub(super) skipped_no_key: usize,
    pub(super) skipped_no_datasource: usize,
}

impl Scan {
    pub(super) fn new(sweep: GenerationSweep) -> Self {
        Self {
            sweep,
            stale_work: Vec::new(),
            total_rollups: 0,
            skipped_no_key: 0,
            skipped_no_datasource: 0,
        }
    }
}

/// One view and the database it runs against.
#[derive(Clone, Copy)]
struct Site<'a> {
    view: &'a oxy_airlayer_compat::View,
    database_name: &'a str,
}

impl Cycle<'_> {
    /// Walk the layer's views against the request.
    pub(super) async fn scan(
        &self,
        views: &[(oxy_airlayer_compat::View, String)],
        resolved: &[Vec<RollupSpec>],
        sweep: GenerationSweep,
    ) -> Scan {
        let mut scan = Scan::new(sweep);
        // `declared` flattens all of `resolved`, while `zip` truncates
        // silently: a length divergence would leave the generation sweep waiting
        // on hashes no iteration here ever probes.
        debug_assert_eq!(views.len(), resolved.len());
        for ((view, database_name), view_rollups) in views.iter().zip(resolved) {
            let site = Site {
                view,
                database_name,
            };
            self.scan_view(site, view_rollups, &mut scan).await;
        }
        scan
    }

    async fn scan_view(&self, site: Site<'_>, view_rollups: &[RollupSpec], scan: &mut Scan) {
        // A targeted rebuild touches one view; don't probe refresh keys (which
        // can mean a warehouse round-trip each) across the rest of the layer.
        if let Some(t) = &self.request.target
            && t.view != site.view.name
        {
            return;
        }
        let rollups: Vec<_> = view_rollups
            .iter()
            .filter(|r| self.request.covers(&site.view.name, &r.name))
            .cloned()
            .collect();
        if rollups.is_empty() {
            return;
        }

        // A fresh multi-tenant workspace may not have every datasource the
        // seed/demo views reference. Skip those views rather than let each
        // rollup hard-fail on `get_connector` and fail the whole cycle.
        if !self.host.views.is_database_configured(site.database_name) {
            self.skip_unconfigured(site, &rollups, scan).await;
            return;
        }

        for rollup in rollups {
            self.scan_rollup(site, rollup, scan).await;
        }
    }

    async fn skip_unconfigured(&self, site: Site<'_>, rollups: &[RollupSpec], scan: &mut Scan) {
        scan.skipped_no_datasource += rollups.len();
        for rollup in rollups {
            // No cycle can rebuild these until the datasource is
            // configured, so holding the generation stamp hostage to them
            // would mean sweeping the whole workspace on every tick
            // forever. Nothing removes them yet — retraction is the only
            // path that drops a manifest entry, and it is reached from a
            // rebuild — so a read still finds the Parquet, since the
            // rollup path resolves no connector.
            scan.sweep.unrebuildable(&rollup.hash);
            self.emit(PreaggEvent::RollupSkippedNoDatasource {
                view: site.view.name.clone(),
                rollup: rollup.name.clone(),
                database: site.database_name.to_string(),
            })
            .await;
        }
    }

    async fn scan_rollup(&self, site: Site<'_>, rollup: RollupSpec, scan: &mut Scan) {
        let refresh_key = rollup_refresh_key(&rollup, site.view);
        // A rollup built by a previous builder generation is wrong
        // regardless of what its refresh key says, so it overrides every
        // freshness gate below exactly the way `force` does.
        let generation_forces = scan.sweep.contains(&rollup.hash);
        let forced = self.request.force || generation_forces;
        // No refresh key means the heartbeat has no way to tell fresh from
        // stale, so it skips. A forced rebuild has a person's answer to
        // that question and builds it anyway.
        if refresh_key.is_none() && !forced {
            scan.skipped_no_key += 1;
            self.emit(PreaggEvent::RollupSkippedNoRefreshKey {
                view: site.view.name.clone(),
                rollup: rollup.name.clone(),
            })
            .await;
            return;
        }
        scan.total_rollups += 1;

        let (current_value, probed_stale, rk_err) =
            self.probe(refresh_key, &rollup, site.database_name).await;
        // Evaluate the key even when forcing — its value is what lands in
        // the manifest, so skipping it would leave the next heartbeat
        // comparing against a stale probe — but let the person's request,
        // not the verdict, decide whether to rebuild.
        let is_stale = probed_stale || forced;

        // A probe that failed is reported either way, but it only *stops*
        // the heartbeat: the probe is how it decides, whereas a forced
        // rebuild has already been decided, and the build itself may well
        // succeed where the key's SQL didn't.
        let probe_failed = rk_err.is_some();
        if let Some(err_msg) = rk_err {
            self.emit(PreaggEvent::RefreshKeyError {
                rollup_hash: rollup.hash.clone(),
                error: err_msg,
            })
            .await;
        }

        if probe_failed && !forced {
            // reported above; the heartbeat leaves it for the next tick
        } else if is_stale {
            scan.stale_work.push(StaleWork {
                view: site.view.clone(),
                rollup,
                current_value,
                database_name: site.database_name.to_string(),
            });
        } else {
            self.emit(PreaggEvent::RollupFresh {
                view: site.view.name.clone(),
                rollup: rollup.name.clone(),
            })
            .await;
        }
    }

    /// The key's verdict: `(current value, is stale, probe error)`.
    async fn probe(
        &self,
        refresh_key: Option<&RefreshKey>,
        rollup: &RollupSpec,
        database_name: &str,
    ) -> (Option<String>, bool, Option<String>) {
        match refresh_key {
            Some(rk) => {
                evaluate_refresh_key(
                    rk,
                    &rollup.hash,
                    &self.cache_dir,
                    self.cache,
                    &*self.host.ctx,
                    database_name,
                )
                .await
            }
            // Forced, and nothing to probe.
            None => (None, true, None),
        }
    }
}
