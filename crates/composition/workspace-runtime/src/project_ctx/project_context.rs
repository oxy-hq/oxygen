//! The four pieces of `agentic_pipeline::platform::ProjectContext` for
//! [`OxyProjectContext`] (depth E6): [`ProjectConnectors`], [`ModelResolver`],
//! [`MetricWorkspace`] and [`ProjectHost`]. The facade's blanket impl makes it
//! a `ProjectContext`. Every piece method is stated, the defaulted ones too
//! (`preview_ctx::tests::every_trait_method_is_overridden`).

use std::sync::Arc;

use agentic_connector::{ConnectorConfig, DatabaseConnector, ProjectConnectors};
use agentic_core::llm::{ModelResolver, ResolvedModelInfo};
use agentic_runtime::airway_request::ResolvedPipelineDestination;
use agentic_runtime::project_host::ProjectHost;
use agentic_runtime::requester::Requester;
use async_trait::async_trait;
use oxy_airlayer_compat::query::{MetricWorkspace, SharedMetricSink};
use oxy_authz::WorkspaceRole;
use oxy_config::model::DatabaseType;

use crate::preagg_context::RollupFreshness;

use super::{
    CredentialUse, OxyProjectContext, airhouse_wire_params, pg_wire_dsn, resolve_connector_impl,
    resolve_model_impl, resolve_pre_built_airhouse,
};

#[async_trait]
impl ProjectConnectors for OxyProjectContext {
    /// `None` while holding writes: the pipeline would build a bare config
    /// unwrapped. [`Self::resolve_pre_built_connector`] answers instead.
    async fn resolve_connector(&self, db_name: &str) -> Option<ConnectorConfig> {
        if self.holds_writes() {
            return None;
        }
        resolve_connector_impl(db_name, &*self.workspace_manager).await
    }

    /// Airhouse only — except while holding writes, when every database is
    /// pre-built here, held.
    async fn resolve_pre_built_connector(
        &self,
        db_name: &str,
    ) -> Option<Arc<dyn DatabaseConnector>> {
        if self.holds_writes() {
            return self.held_pre_built(db_name).await;
        }
        resolve_pre_built_airhouse(
            db_name,
            &*self.workspace_manager,
            self.subject,
            self.role.clone(),
            self.host.pool_ceiling(),
        )
        .await
    }

    /// The read-only Airhouse connector for an `airhouse_managed` database,
    /// held while this context holds writes (a preview-pinned request, a
    /// custom app's staging or sandbox ask); see [`Self::read_only_from`].
    async fn read_only_connector(&self, db_name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        self.read_only_from(db_name, || {
            crate::connector::resolve_read_only_airhouse(
                db_name,
                &*self.workspace_manager,
                self.subject,
                self.role.clone(),
                self.host.pool_ceiling(),
            )
        })
        .await
    }
}

#[async_trait]
impl ModelResolver for OxyProjectContext {
    async fn resolve_model(
        &self,
        model_ref: Option<&str>,
        has_explicit_model: bool,
    ) -> Option<ResolvedModelInfo> {
        resolve_model_impl(model_ref, has_explicit_model, &*self.workspace_manager).await
    }
}

impl MetricWorkspace for OxyProjectContext {
    fn metric_sink(&self) -> Option<SharedMetricSink> {
        // Only hand back a sink when an observability store is actually
        // registered (the host's `MetricUsage` port says, at call time). A run
        // with `OXY_OBSERVABILITY_BACKEND` unset (or an unrecognised label) has none
        // — not `--enterprise`, which does not gate observability — and the
        // adapter's first call would just log-and-skip anyway —
        // returning `None` here keeps the pipeline hot path free of the
        // atomic load + tracing::warn on every query.
        let usage = self.host.metric_usage();
        if !usage.is_recording() {
            return None;
        }
        Some(Arc::new(crate::metric_sink::OxyAnalyticsMetricSink::new(
            usage,
        )))
    }

    fn metric_tree_runner(&self) -> Option<Arc<dyn oxy_airlayer_compat::MetricTreeRunner>> {
        // Background paths (scheduler, recovery) leave subject + role unset;
        // the metric-tree ops need both to mint Airhouse credentials, so we
        // only expose the runner for HTTP-driven runs that carried them in.
        let user_id = self.subject?;
        let role = self.role.clone()?;
        Some(crate::metric_tree_runner::make_runner(
            self.workspace_manager.clone(),
            user_id,
            role,
            self.runner_preagg(RollupFreshness::ServeStale),
            self.semantic_scan_root(),
            crate::connector::ConnectPolicy::new(self.holds_writes(), self.host.connect_ports()),
        ))
    }

    fn metric_tree_runner_system(&self) -> Option<Arc<dyn oxy_airlayer_compat::MetricTreeRunner>> {
        // Cron-driven scans don't have a user — mint with nil UUID + Owner
        // so the Airhouse credential resolves with admin read access.
        // Real per-user scoping is enforced upstream when a human triggers
        // a scan via the HTTP endpoint.
        //
        // THREAT-MODEL: anomaly rows produced here (observed, expected,
        // period_*) are visible to all workspace members including Viewers.
        // If warehouse-level RLS is part of the deployment threat model,
        // consider restricting the inbox payload for non-admin roles or
        // running the system scan with a read-only service account that
        // matches the most restrictive tenant RLS policy.
        // The rollup short-circuit the request-driven sibling gets, with one
        // difference: `RequireFresh`. The scheduled scan persists what it
        // computes to the Insights Inbox and an unhealthy transition pages
        // Slack, so a rollup whose newest buckets are missing must fall
        // through to the warehouse rather than read as a drop. Without the
        // cache here at all, the scheduled scan and the manual
        // `POST /semantic/anomalies/scan` of the SAME monitor answered from
        // different tiers and could write different anomalies for the same
        // monitor and granularity.
        //
        // Off while holding writes: its callers persist what it computes.
        if self.holds_writes() {
            return None;
        }
        Some(crate::metric_tree_runner::make_runner(
            self.workspace_manager.clone(),
            uuid::Uuid::nil(),
            WorkspaceRole::Owner,
            self.runner_preagg(RollupFreshness::RequireFresh),
            // The compile-boundary scan root when this context carries one.
            // Without it the runner parses the semantic model out of
            // `working_copy().root()`, and every caller of this accessor is a
            // background one that may be running where that directory is not —
            // or, for workspace health, where it holds edits nobody promoted.
            self.semantic_scan_root(),
            crate::connector::ConnectPolicy::new(false, self.host.connect_ports()),
        ))
    }

    /// Off while holding writes: the anomaly tools write anomaly rows.
    fn anomaly_store(&self) -> Option<Arc<dyn oxy_airlayer_compat::anomaly_store::AnomalyStore>> {
        if self.holds_writes() {
            return None;
        }
        let db = self.db.clone()?;
        Some(self.host.monitoring().anomaly_store(db))
    }
}

#[async_trait]
impl ProjectHost for OxyProjectContext {
    fn workspace_id(&self) -> uuid::Uuid {
        self.workspace_manager.workspace_id()
    }

    /// Set only on the background driver's contexts; see `revision_rebuild`.
    async fn rebuilt_at_current_revision(&self) -> Option<Arc<Self>> {
        self.rebuilt_if_stale().await
    }

    fn requester(&self) -> Option<Requester> {
        self.subject.map(|user_id| Requester {
            user_id,
            role: self.role.as_ref().map(|r| r.as_str().to_string()),
        })
    }

    /// Project timezone from `config.yml`, parsed to a [`chrono_tz::Tz`].
    ///
    /// Deliberately lenient: an unrecognized IANA name warns and falls back to
    /// UTC rather than failing. `config.yml` is project-wide, so a typo here
    /// should not take down every agent and the server. (The per-agent
    /// `.agentic.yml` `timezone:` is validated strictly instead — a bad value
    /// fails just that agent at build time via `ConfigError::InvalidTimezone`.)
    fn timezone(&self) -> Option<chrono_tz::Tz> {
        let raw = self.workspace_manager.timezone()?;
        match raw.parse::<chrono_tz::Tz>() {
            Ok(tz) => Some(tz),
            Err(_) => {
                tracing::warn!(
                    timezone = raw,
                    "config.yml `timezone:` is not a valid IANA timezone name \
                     (expected e.g. `America/Los_Angeles`); falling back to UTC. \
                     Relative dates like \"yesterday\" may resolve a day off until \
                     the value is corrected in config.yml."
                );
                None
            }
        }
    }

    /// `None` while holding writes: a destination is where a pipeline writes.
    async fn resolve_pipeline_destination(
        &self,
        db_name: &str,
        dataset_name: &str,
    ) -> Option<ResolvedPipelineDestination> {
        if self.holds_writes() {
            return None;
        }
        let db = self.workspace_manager.resolve_database(db_name).ok()?;
        match &db.database_type {
            // Postgres/Redshift: `resolve_connector` already substituted
            // secrets into the connection params.
            // Per-org OLTP. The pipeline writes into `raw_<dataset_name>` as
            // that source's own writer role — NOT the analyst the query path
            // resolves, which is read-only by design.
            //
            // `dataset_name` picks the writer, so two pipelines landing into one
            // org's database each get their own credential and neither can
            // touch the other's schema. That is why this resolver takes it:
            // without it there is only a database name, and a database holds
            // every source.
            DatabaseType::PostgresManaged(_) => {
                let workspace_id = self.workspace_manager.workspace_id();
                let writer = oxy_oltp::schema::WriterRef::pipeline(dataset_name)
                    .map_err(|e| {
                        tracing::warn!(
                            dataset_name,
                            "airway: not a usable postgres_managed source name: {e}"
                        );
                    })
                    .ok()?;
                let db = oxy_platform::db::establish_connection().await.ok()?;
                let conn =
                    oxy_oltp::resolver::resolve_writer_connection(&db, workspace_id, &writer)
                        .await
                        .map_err(|e| {
                            tracing::warn!(
                                db_name,
                                dataset_name,
                                "airway: no OLTP writer for this source — provision it with \
                         `oxyc oltp provision --org <org> --writer pipeline:{dataset_name}`: {e}"
                            );
                        })
                        .ok()?;
                Some(ResolvedPipelineDestination {
                    kind: "postgres".to_string(),
                    connection_string: conn.dsn,
                    // `raw_<source>`, the only schema this credential can write.
                    dataset_name_override: Some(conn.schema),
                })
            }
            DatabaseType::Postgres(_) | DatabaseType::Redshift(_) => {
                match self.resolve_connector(db_name).await? {
                    ConnectorConfig::Postgres(c) | ConnectorConfig::Redshift(c) => {
                        Some(ResolvedPipelineDestination {
                            kind: "postgres".to_string(),
                            connection_string: pg_wire_dsn(
                                &c.user,
                                &c.password,
                                &c.host,
                                c.port,
                                &c.database,
                            ),
                            dataset_name_override: None,
                        })
                    }
                    _ => None,
                }
            }
            // Airhouse speaks the Postgres wire protocol; `airhouse_managed`
            // mints an ephemeral per-subject credential here. `PerRequest`,
            // deliberately: this hands a DSN to airway, which opens its own
            // connection and pools nothing, so the requester is the only one
            // who uses it and naming them is exact. (The shared query pool
            // takes `SharedPool` instead — see `CredentialUse`.)
            DatabaseType::Airhouse(_) | DatabaseType::AirhouseManaged(_) => {
                match airhouse_wire_params(
                    &db,
                    &*self.workspace_manager,
                    self.subject,
                    self.role.clone(),
                    CredentialUse::PerRequest,
                )
                .await
                {
                    // `expires_at` is unused here: airway opens its own
                    // connection from this DSN and pools nothing, so there is
                    // no held connection for a deadline to retire.
                    Ok(p) => Some(ResolvedPipelineDestination {
                        kind: "airhouse".to_string(),
                        connection_string: pg_wire_dsn(
                            &p.user,
                            &p.password,
                            &p.host,
                            p.port,
                            &p.database,
                        ),
                        dataset_name_override: None,
                    }),
                    Err(e) => {
                        tracing::warn!(
                            db = %db_name,
                            "airway airhouse destination resolve failed: {e}"
                        );
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// The row the ref names, by `ConfigManager::agent_by_ref`, on every
    /// role. Always an answer, never `Ok(None)`: see `agent_lookup.rs`.
    async fn resolve_agent(
        &self,
        agent_ref: &str,
    ) -> Result<Option<String>, agentic_runtime::workspace_host::WorkspaceReadError> {
        self.agent_yaml(agent_ref).await
    }

    /// From the revision this context is pinned to, or the working copy on
    /// a node reading one — `ConfigManager` decides, on every role. See
    /// `context_documents.rs`.
    async fn resolve_context_documents(
        &self,
        patterns: &[String],
    ) -> Result<Option<Vec<String>>, agentic_runtime::workspace_host::WorkspaceReadError> {
        self.context_documents(patterns).await
    }

    async fn resolve_secret(&self, var_name: &str) -> Option<String> {
        match self
            .workspace_manager
            .secrets()
            .resolve_secret(var_name)
            .await
        {
            Ok(Some(v)) => return Some(v),
            Ok(None) => {}
            Err(e) => tracing::warn!(
                key_var = %var_name,
                error = %e,
                "secrets_manager.resolve_secret failed; falling back to std::env::var"
            ),
        }
        super::env_fallback(self.workspace_manager.secrets(), var_name)
    }

    async fn persist_secret(&self, var_name: &str, value: &str) -> Result<(), String> {
        // Atomic upsert: a single UPDATE when the secret exists (no
        // remove/recreate window), create when it doesn't. On a fresh
        // env-only token this writes a DB secret that then takes
        // precedence (DB-first fallback storage). created_by is the
        // requesting user — `secrets.created_by` is NOT NULL with an FK to
        // `users`, so a hardcoded Uuid::nil() INSERT (a first-time write,
        // e.g. rotating QB_REFRESH_TOKEN into a project that never had it)
        // violates fk_secrets_created_by. self.subject is set by
        // build_project_context(user.id); nil only for subject-less cron.
        if self.holds_writes() {
            return Err(self.hold_wording().refusal(&format!("Secret `{var_name}`")));
        }
        self.secret_writes
            .secret_writer()
            .upsert_secret(
                var_name,
                value,
                self.subject.unwrap_or_else(uuid::Uuid::nil),
            )
            .await
            .map_err(|e| format!("persist secret `{var_name}`: {e}"))
    }

    /// Off while holding writes: a scan persists anomalies.
    fn as_monitor_scan_port(&self) -> Option<&dyn agentic_runtime::monitor_scan::MonitorScanPort> {
        (!self.holds_writes()).then_some(self as _)
    }

    fn compile_dispatcher(
        &self,
    ) -> Option<std::sync::Arc<dyn agentic_runtime::compile_dispatch::CompileDispatcher>> {
        // The dispatcher only needs the DB; the rest comes from the
        // TaskSpec::Compile payload. Background / CLI paths that leave
        // `db` unset get None and Compile fails with a clear message. Off
        // while holding writes: a compile writes a revision.
        if self.holds_writes() {
            return None;
        }
        let db = self.db.clone()?;
        Some(self.host.dispatcher_for(db))
    }

    /// A context built for a held request is a preview: the pipeline builds it
    /// no automation runner, gives it no builder bridges, and refuses its
    /// Airway steps. See [`super::preview_hold`].
    fn is_workspace_preview(&self) -> bool {
        self.holds_writes()
    }

    /// The custom app whose staging ask this context holds for, so its run is
    /// stamped with the app.
    fn staging_app_id(&self) -> Option<uuid::Uuid> {
        self.hold_scope()?.app_id()
    }

    /// The host's call gate: the org's model-call kill switch applies to
    /// every run this context starts.
    fn llm_call_gate(&self) -> Arc<dyn agentic_core::llm::LlmCallGate> {
        self.host.llm_call_gate()
    }

    /// The `react_runtime` flag for the workspace's org; `false` when the
    /// org cannot be read.
    async fn react_runtime_enabled(&self) -> bool {
        self.react_runtime_flag().await
    }

    /// The `react_memory` flag for the workspace's org; `false` when the org
    /// cannot be read.
    async fn react_memory_enabled(&self) -> bool {
        self.org_flag(oxy_shared::feature_flags::REACT_MEMORY).await
    }

    /// The bucket (or, with none, the state directory), for every served run:
    /// a result is Oxy's copy of a query the person already ran, not an app's
    /// side effect, so a context holding writes stores it too.
    fn result_archive(&self) -> Option<Arc<dyn agentic_runtime::react::ResultArchive>> {
        Some(Arc::new(crate::react_results::BlobResultArchive::from_env()))
    }

    /// The sandbox whose ask this context holds for; `None` for staging's.
    fn sandbox_environment(&self) -> Option<String> {
        let scope = self.hold_scope()?;
        scope
            .environment()
            .filter(|e| **e != oxy_shared::custom_app_environment::AppEnvironment::Staging)
            .map(|e| e.name())
    }

    /// `None`: a request context is never a staff dry run's platform (that is
    /// `PreviewPlatformContext`); a held request is a preview through
    /// [`ProjectHost::is_workspace_preview`] instead. Stated, not defaulted, so
    /// a new piece method cannot be left to its default unnoticed.
    fn preview_scope(&self) -> Option<agentic_runtime::preview_scope::PreviewScope> {
        None
    }

    /// `None`: the agent's own engine. A test seam only, which a production
    /// host never overrides; stated so the every-method guard holds.
    fn react_engine(&self) -> Option<Box<dyn agentic_core::react::Engine>> {
        None
    }
}
