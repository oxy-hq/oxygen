//! The custom-app fleet jobs (`custom_apps_seams::fleet_jobs`) and the storage
//! jobs' fleet-claim port, out of `custom_apps_seams` so that file stays within
//! the size limit. The sweeps that queue tasks take the task queue from
//! [`crate::runtime_host::task_queue`] (ac1f-5).

use std::sync::Arc;

use crate::router::FleetJobSeam;
use oxy_api_custom_apps::catalog_installs::sweep as catalog_installs_sweep;
use oxy_api_custom_apps::custom_apps_usage_backfill;
use oxy_api_custom_apps_data::app_events::relay as app_events_relay;
use oxy_api_custom_apps_data::app_events::retention as app_events_retention;
use oxy_api_custom_apps_data::app_events::table_watch as app_table_watch;
use oxy_api_custom_apps_data::oltp_changes::relay::sweep as oltp_changes_sweep;
use oxy_custom_apps::storage::{retention, sweeper};

use super::custom_apps_publisher;

/// The storage jobs' fleet claims (`oxy_custom_apps::storage::fleet_claims`,
/// domain CA6) over `oxy_host_dispatch::fleet_claim` and `fleet_job_claims`:
/// the port's one implementation.
pub(crate) struct FleetClaimRows;

#[async_trait::async_trait]
impl oxy_custom_apps::storage::fleet_claims::FleetClaims for FleetClaimRows {
    async fn claim_once(
        &self,
        db: &sea_orm::DatabaseConnection,
        job: &str,
        key: &str,
    ) -> Result<bool, sea_orm::DbErr> {
        oxy_host_dispatch::fleet_claim::claim_once(db, job, key).await
    }

    async fn run_claimed(
        &self,
        (db, shutdown): (
            sea_orm::DatabaseConnection,
            tokio_util::sync::CancellationToken,
        ),
        job: &'static str,
        interval: std::time::Duration,
        pass: Box<dyn FnMut() -> oxy_custom_apps::storage::fleet_claims::Pass + Send>,
    ) {
        oxy_host_dispatch::fleet_claim::run_claimed(
            db,
            job,
            interval,
            shutdown.cancelled_owned(),
            pass,
        )
        .await
    }
}

/// The custom-app jobs whose answer is global rather than per replica. Every
/// process that runs singleton work starts them — each `oxy worker`, and an
/// `all`/`ide` serve — and each claims its interval in `fleet_job_claims`, so
/// the fleet runs it once per interval (`crate::drivers::fleet_jobs`).
pub(crate) fn fleet_jobs() -> Vec<FleetJobSeam> {
    super::session_insights::with_fleet_jobs(vec![
        // Verify that the asset bucket enforces the TTL classes this binary
        // stamps on objects: once per build across the fleet.
        FleetJobSeam {
            name: "custom_app_asset_lifecycle_verify",
            start: |deps| {
                retention::spawn_lifecycle_verify(
                    (deps.db.clone(), crate::BUILD_COMMIT),
                    Arc::new(FleetClaimRows),
                )
            },
        },
        // Re-measure each app's asset silo into `app_storage_usage`. Claimed per
        // interval, or every replica would multiply the S3 LIST cost.
        FleetJobSeam {
            name: "custom_app_storage_sweeper",
            start: |deps| {
                sweeper::spawn_periodic_sweep(
                    (deps.db.clone(), deps.shutdown.clone()),
                    Arc::new(FleetClaimRows),
                )
            },
        },
        // Queue the usage backfill for each workspace that has an Airhouse and
        // is not yet marked finished. Claimed per interval: two replicas
        // sweeping would only race to queue the same tasks.
        FleetJobSeam {
            name: "custom_app_usage_backfill_sweep",
            start: |deps| {
                custom_apps_usage_backfill::spawn_sweep(
                    deps.db.clone(),
                    crate::runtime_host::task_queue(),
                    deps.shutdown.clone(),
                )
            },
        },
        // Queue a relay for every org whose events outbox has a row waiting,
        // catching what a crash left behind, and log a stale outbox. Claimed
        // per interval: two replicas sweeping would only race to queue the
        // same relays.
        FleetJobSeam {
            name: app_events_relay::SWEEP_JOB,
            start: |deps| {
                app_events_relay::spawn_sweep(
                    deps.db.clone(),
                    crate::runtime_host::task_queue(),
                    deps.shutdown.clone(),
                )
            },
        },
        // Sync a dead task into its delivery, expire what is unfinished at 30
        // days, and prune events and schema revisions past retention. Claimed
        // per interval: two replicas would only race over the same batches.
        FleetJobSeam {
            name: app_events_retention::SWEEP_JOB,
            start: |deps| {
                app_events_retention::spawn_retention(deps.db.clone(), deps.shutdown.clone())
            },
        },
        // Queue a pass for every environment with a watched table (the writers
        // a host nudge never sees: pipelines, rollups), and copy new events
        // into the Airhouse event log. Claimed per interval.
        FleetJobSeam {
            name: app_table_watch::SWEEP_JOB,
            start: |deps| {
                app_table_watch::spawn_sweep(
                    deps.db.clone(),
                    crate::runtime_host::task_queue(),
                    deps.shutdown.clone(),
                )
            },
        },
        // Queue a change stream relay for every production mark that is due
        // (the nudge's backstop, every 5 s), and log a stale one. Platform
        // database only: it never opens an org's store. Claimed per interval.
        FleetJobSeam {
            name: oltp_changes_sweep::SWEEP_JOB,
            start: |deps| {
                oltp_changes_sweep::spawn_sweep(
                    deps.db.clone(),
                    crate::runtime_host::task_queue(),
                    deps.shutdown.clone(),
                )
            },
        },
        // Nudge every mark once a week, so each store is drained whatever its
        // marks said. Claimed per interval.
        FleetJobSeam {
            name: oltp_changes_sweep::WEEKLY_JOB,
            start: |deps| oltp_changes_sweep::spawn_weekly(deps.db.clone(), deps.shutdown.clone()),
        },
        // Keep every default catalog app installed in every org with a
        // workspace, and bring each waiting install's store to production
        // once an operator has provisioned it. Claimed per interval.
        FleetJobSeam {
            name: catalog_installs_sweep::SWEEP_JOB,
            start: |deps| {
                catalog_installs_sweep::spawn_sweep(
                    deps.db.clone(),
                    deps.shutdown.clone(),
                    custom_apps_publisher().oltp,
                )
            },
        },
        // The read plane's lake sweep. Claimed per interval.
        crate::custom_apps_read_plane::lake_sweep_seam(),
        // Real inbound mail: the SES queue's reader and the held-mail expiry
        // sweep. Off unless the queue, the bucket and the domain are set. It
        // takes no claim: SQS hides a message from other readers, and the
        // pipeline queues once per mail id.
        FleetJobSeam {
            name: crate::mail_in_reader::JOB,
            start: crate::mail_in_reader::start,
        },
    ])
}
