//! The custom-app read plane's fan-out, wired at the composition root
//! (`internal-docs/custom-app-function-read-plane.md`, "F. Fan-out"): the one
//! `RelationInvalidator` every writer announces through, the listener every
//! serve process opens at boot, the lake sweep, and the lake-write observer a
//! finished airway load announces through.
//!
//! `custom_apps_seams` lists the seams here among the others;
//! `runtime_host::run_observers` hands [`lake_writes`] to every run.

use std::sync::{Arc, OnceLock};

use agentic_core::run_observers::{LakeWrite, LakeWriteObserver, LakeWritten};
use oxy_api_custom_apps_functions::custom_apps_functions::read_plane::{self, lake_sweep};
use oxy_api_custom_apps_serve::fn_events;
use oxy_custom_apps::planes::read_plane_notify::PgNotifyInvalidator;
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, RelationInvalidator, RelationKey, Scope,
};
use sea_orm::DatabaseConnection;

use crate::router::{BackgroundSeam, FleetJobSeam};

/// The read plane's `RelationInvalidator` (`oxy_shared::read_plane`): its one
/// production implementation, `pg_notify` on the read plane's channel, gated
/// to projects with a `readOnly` function in an org the `fn_read_plane` flag
/// serves (read through [`crate::workspace_ports::feature_flags`]). One per
/// process, so its gate is read once a second at most; the first database it
/// is given is kept.
///
/// Every writer that announces takes it from here: the lake sweep, a finished
/// airway run ([`lake_writes`]), and the function host, whose writes a run
/// announces once per invocation.
pub(crate) fn relation_invalidator(db: DatabaseConnection) -> Arc<dyn RelationInvalidator> {
    static INVALIDATOR: OnceLock<Arc<dyn RelationInvalidator>> = OnceLock::new();
    INVALIDATOR
        .get_or_init(|| {
            Arc::new(PgNotifyInvalidator::new(
                db,
                crate::workspace_ports::feature_flags(),
            ))
        })
        .clone()
}

/// The function host's way to [`relation_invalidator`]: the executor that
/// hands it out (`DataPlaneQueryExecutor`) is built synchronously, before any
/// database is open, so this opens the platform database (one pool per
/// process) at the first announcement and goes through the same invalidator.
pub(crate) fn function_host_invalidator() -> Arc<dyn RelationInvalidator> {
    Arc::new(OnPlatformDatabase)
}

/// [`relation_invalidator`] over the platform database, opened when needed.
struct OnPlatformDatabase;

#[async_trait::async_trait]
impl RelationInvalidator for OnPlatformDatabase {
    async fn invalidate(&self, invalidation: Invalidation) {
        match oxy_platform::db::establish_connection().await {
            Ok(db) => relation_invalidator(db).invalidate(invalidation).await,
            Err(e) => tracing::warn!(error = %e, "a function's writes were not announced"),
        }
    }
}

/// The read plane's listener (correctness rule 13): every serve process's
/// result cache is served only while it is attached, so it opens at boot, on
/// the task router's connection settings like the tail's.
pub(crate) fn listener_seam() -> BackgroundSeam {
    BackgroundSeam {
        name: "custom_app_fn_events_listener",
        start: |deps| {
            use crate::listener::{listener_factory_from_env, listener_tls_verification_from_env};
            match (
                listener_factory_from_env(),
                listener_tls_verification_from_env(),
            ) {
                (Ok(factory), Ok(tls)) => {
                    // This process's result cache, the function host's, behind
                    // the serve surface's `ReadPlaneCache` port (C7-prep).
                    fn_events::listener::install(
                        factory,
                        tls,
                        deps.shutdown.clone(),
                        std::sync::Arc::new(read_plane::ProcessReadPlaneCache),
                    );
                }
                (Err(e), _) | (_, Err(e)) => {
                    tracing::warn!(error = %e, "custom-app read plane listener not installed")
                }
            }
            None
        },
    }
}

/// The custom-app log tail's listener rides the task router's connection
/// settings, for the same reason chat's does. Installed, not started: the
/// connection opens on this process's first tail, and most processes never
/// hold one.
pub(crate) fn tail_listener_seam() -> BackgroundSeam {
    BackgroundSeam {
        name: "custom_app_tail_listener",
        start: |deps| {
            use crate::listener::{listener_factory_from_env, listener_tls_verification_from_env};
            match (
                listener_factory_from_env(),
                listener_tls_verification_from_env(),
            ) {
                (Ok(factory), Ok(tls)) => {
                    oxy_api_custom_apps_serve::custom_apps_tail::listener::install(
                        factory,
                        tls,
                        deps.shutdown.clone(),
                    )
                }
                (Err(e), _) | (_, Err(e)) => {
                    tracing::warn!(error = %e, "custom-app log tail listener not installed")
                }
            }
            None
        },
    }
}

/// The sending half of the app resolution cache's fan-out
/// (`oxy_custom_apps::cache_broadcast`): the one task that turns the drops this
/// process's mutations queue into `NOTIFY`s. Every serve process runs it, since
/// any of them can handle a publish, a pause or a rename. The hearing half is
/// the listener above, on the same connection. A worker pod starts no
/// background seams, so a drop one makes (the catalog install sweep is the one
/// job there that can) is dropped and counted, and the other servers wait out
/// the 60 s TTL for it; it is not an operator's control.
pub(crate) fn app_cache_broadcast_seam() -> BackgroundSeam {
    BackgroundSeam {
        name: "custom_app_cache_broadcast",
        start: |deps| {
            oxy_custom_apps::cache_broadcast::set_observer(count_broadcast);
            let rx = oxy_custom_apps::cache_broadcast::install()?;
            Some(oxy_custom_apps::planes::app_cache_notify::spawn(
                deps.db.clone(),
                deps.shutdown.clone(),
                rx,
            ))
        },
    }
}

/// The sending half of the realtime rooms
/// (`oxy_api_custom_apps_serve::rooms`): what this server's people do, told to
/// the other servers. The hearing half is the listener above. It sends nothing
/// while nobody is in a room here.
pub(crate) fn rooms_seam() -> BackgroundSeam {
    BackgroundSeam {
        name: "custom_app_rooms",
        start: |deps| {
            use oxy_api_custom_apps_serve::rooms::{bus, process_hub};
            Some(bus::spawn(
                process_hub().clone(),
                Arc::new(bus::PgRoomBus(deps.db.clone())),
                deps.shutdown.clone(),
            ))
        },
    }
}

/// Count one announcement's outcome (`oxy.custom_app.cache.broadcast`).
fn count_broadcast(outcome: oxy_custom_apps::cache_broadcast::Outcome) {
    use oxy_custom_apps::cache_broadcast::Outcome;
    use oxy_telemetry::metrics::app_cache_instruments::{BroadcastOutcome, record_cache_broadcast};
    record_cache_broadcast(match outcome {
        Outcome::Sent => BroadcastOutcome::Sent,
        Outcome::Failed => BroadcastOutcome::Failed,
        Outcome::Dropped => BroadcastOutcome::Dropped,
    });
}

/// Tell every process which lake tables a write no function made changed
/// (pipelines, rollups, SQL), for the projects with a `reactive` function in
/// an org the `fn_read_plane` flag serves. Claimed per interval.
pub(crate) fn lake_sweep_seam() -> FleetJobSeam {
    FleetJobSeam {
        name: lake_sweep::SWEEP_JOB,
        start: |deps| {
            lake_sweep::spawn_sweep(
                deps.db.clone(),
                deps.shutdown.clone(),
                relation_invalidator(deps.db.clone()),
                crate::workspace_ports::feature_flags(),
                oxy_api_custom_apps_data::app_events::table_watch::reader::reader,
            )
        },
    }
}

/// The run observer a task that wrote a workspace's lake tells (a finished
/// airway load: `agentic_airway::read_plane`), as the read plane's fan-out:
/// what it wrote reaches every process's result cache now, not one lake sweep
/// later. Part of every `RunObservers` this binary builds.
pub(crate) fn lake_writes() -> Arc<dyn LakeWriteObserver> {
    Arc::new(LakeFanOut)
}

/// [`lake_writes`]: each write as one invalidation, through
/// [`relation_invalidator`] on the process's pool.
struct LakeFanOut;

#[async_trait::async_trait]
impl LakeWriteObserver for LakeFanOut {
    async fn lake_written(&self, write: LakeWrite) {
        match oxy_platform::db::establish_connection().await {
            Ok(db) => {
                relation_invalidator(db)
                    .invalidate(invalidation_of(write))
                    .await
            }
            // Lost, as a NOTIFY that fails is: the lake sweep still finds the
            // tables within its interval.
            Err(e) => tracing::warn!(
                workspace_id = %write.workspace_id,
                writer = write.writer,
                error = %e,
                "read plane: a lake write was not announced"
            ),
        }
    }
}

/// A lake write as the read plane names it: lake relations of the workspace's
/// project, each named once, a schema or the whole lake as a wildcard.
fn invalidation_of(write: LakeWrite) -> Invalidation {
    let key = |schema: Option<&str>, table: Option<&str>| {
        RelationKey::new(Plane::Lake, lake_sweep::LAKE_HOME, schema, table)
    };
    let mut relations: Vec<RelationKey> = match &write.written {
        LakeWritten::Tables(tables) => tables
            .iter()
            .map(|(schema, table)| key(Some(schema), Some(table)))
            .collect(),
        LakeWritten::Schema(schema) => vec![key(Some(schema), None)],
        LakeWritten::Anywhere => vec![key(None, None)],
    };
    relations.sort();
    relations.dedup();
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id: write.workspace_id,
        source: write.writer.to_string(),
        scope: Scope::Relations(relations),
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn lake(schema: Option<&str>, table: Option<&str>) -> RelationKey {
        RelationKey::new(Plane::Lake, "lake", schema, table)
    }

    fn write(written: LakeWritten) -> LakeWrite {
        LakeWrite {
            workspace_id: Uuid::new_v4(),
            writer: "airway",
            written,
        }
    }

    /// Each table once, as the read plane names it (lowercased), under the
    /// workspace's project and the writer's name.
    #[test]
    fn tables_are_lake_relations_of_the_workspace() {
        let w = write(LakeWritten::Tables(vec![
            ("Raw".into(), "Orders".into()),
            ("raw".into(), "orders".into()),
            ("sales".into(), "lines".into()),
        ]));
        let workspace_id = w.workspace_id;
        let i = invalidation_of(w);
        assert_eq!((i.project_id, i.source.as_str()), (workspace_id, "airway"));
        assert_eq!(
            i.scope,
            Scope::Relations(vec![
                lake(Some("raw"), Some("orders")),
                lake(Some("sales"), Some("lines")),
            ])
        );
    }

    /// A schema is every table in it; anywhere is every lake relation.
    #[test]
    fn a_schema_or_anywhere_is_a_wildcard() {
        let schema = invalidation_of(write(LakeWritten::Schema("Raw".into())));
        assert_eq!(
            schema.scope,
            Scope::Relations(vec![lake(Some("raw"), None)])
        );
        let anywhere = invalidation_of(write(LakeWritten::Anywhere));
        assert_eq!(anywhere.scope, Scope::Relations(vec![lake(None, None)]));
    }
}
