//! Everything a preview run needs from an Airhouse, as one port: where its
//! batches run (the S5 [`PreviewAirhouseBackend`]), how its schemas come to
//! exist (registry row first, then the DDL: [`PreviewSchemas`]),
//! whether this deployment can confine a preview Writer at all, the tenants'
//! DuckLake catalog, and whether a registered sandbox company may still be
//! sampled.
//!
//! This crate defines the port and never implements it for production: the
//! workspace's own Airhouse (`WorkspaceAirhouse`, through the token broker,
//! the previews registry and its DDL) and the in-process DuckDB stand-in are
//! `oxy-api-previews`', since depth E4 (2026-11-29), so this crate does not
//! depend on `oxy-previews`. Every constructor that drives a preview run
//! takes the port as a required argument, and `oxy-server` hands it the
//! workspace's Airhouse: a missing wire does not compile. No method has a
//! default body, so an implementation answers each question itself.

use std::sync::Arc;

use agentic_core::preview_sample::SandboxSource;
use async_trait::async_trait;
use oxy_sql_rules::preview_sql::{PreviewNamespace, Refused};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::backend::PreviewAirhouseBackend;

/// Whether preview writes can land on this Airhouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Writers {
    /// A Writer confined to the preview's schemas can be minted: writes land
    /// in the preview.
    Confined,
    /// It cannot (an Airhouse older than 0.1.49, one that did not answer, or
    /// none at all): the preview's writes stay held, as in phase 2a. Never a
    /// live write.
    Unavailable(String),
}

/// Why a preview schema could not be made ready
/// ([`PreviewSchemas::ensure_schema`]). Each arm renders exactly as the
/// previews registry's error it stands for (`oxy_previews::registry::
/// RegistryError`), so what a refused step says is what it said before.
#[derive(Debug, thiserror::Error)]
pub enum PreviewSchemaError {
    /// Nothing may be written there: the live schema has no preview stand-in,
    /// or the schema is not the preview's. The write must be refused, not
    /// retried.
    #[error(transparent)]
    Refused(#[from] Refused),
    /// Reading or writing the registry row failed.
    #[error("database error: {0}")]
    Db(String),
    /// The row is written; creating the schema failed. Retrying is safe.
    #[error("creating the preview schema: {0}")]
    Ddl(String),
}

/// Why a registered sandbox company may not be sampled
/// ([`PreviewAirhousePorts::check_sandbox`]).
#[derive(Debug, thiserror::Error)]
pub enum SandboxRefusal {
    /// The check itself could not run (a database read failed).
    #[error("{0}")]
    Internal(String),
    /// The sandbox is refused: what the sources guard said, verbatim.
    #[error("{0}")]
    Refused(String),
}

#[async_trait]
pub trait PreviewAirhousePorts: Send + Sync {
    /// Where preview `ns`'s batches run.
    fn backend(&self, workspace_id: Uuid, ns: &PreviewNamespace)
    -> Arc<dyn PreviewAirhouseBackend>;

    /// How preview `ns`'s schemas come to exist ([`PreviewSchemas`]): one
    /// handle per preview run, so its DDL connection is opened once and
    /// reused, and a statement that timed out fails every one after it
    /// rather than reconnecting.
    fn schemas(&self, workspace_id: Uuid, ns: &PreviewNamespace) -> Arc<dyn PreviewSchemas>;

    /// Whether `sandbox`, registered for one of `workspace_id`'s pipelines,
    /// may still be sampled: checked again at run time, against today's
    /// production and apps, as its save checked it.
    async fn check_sandbox(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        sandbox: &SandboxSource,
    ) -> Result<(), SandboxRefusal>;

    /// Asked before a step's writes are prepared: can this deployment confine
    /// a preview Writer at all? `Err` when it could not be asked.
    async fn deployment_writers(&self) -> Result<Writers, String>;

    /// Asked once the step's schemas are known, before any of them is
    /// created: a Writer confined to exactly `schemas`. `Err` is a refusal
    /// or a failure that fails the step.
    async fn confine_writer(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
        schemas: &[String],
    ) -> Result<Writers, String>;

    /// The tenants' DuckLake catalog, when the deployment names it. `None`
    /// refuses every catalog-qualified name.
    fn catalog(&self) -> Option<String>;

    /// A Postgres-wire DSN on a Writer confined to exactly `schemas`: an
    /// Airway sample's destination. [`PipelineWriter::Unavailable`] where no
    /// confined Writer can be minted: the sample is refused there.
    async fn pipeline_writer(
        &self,
        workspace_id: Uuid,
        ns: &PreviewNamespace,
        schemas: &[String],
    ) -> Result<PipelineWriter, String>;
}

/// One preview's schemas: the registry row first, then the DDL.
#[async_trait]
pub trait PreviewSchemas: Send + Sync {
    /// The only way one of the preview's schemas comes to exist: register its
    /// stand-in for `live_schema` (re-arming its expiry), then, when the
    /// preview has not created it yet, create it under the row's lock.
    /// Returns the schema's name. A schema that already existed and is not
    /// the preview's is [`PreviewSchemaError::Refused`], now and every time
    /// after.
    async fn ensure_schema(
        &self,
        db: &DatabaseConnection,
        live_schema: &str,
        run_id: &str,
    ) -> Result<String, PreviewSchemaError>;
}

/// Where an Airway sample may land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PipelineWriter {
    /// A DSN whose credential writes only the preview schemas it was minted for.
    Dsn(String),
    /// No confined Writer here (an Airhouse older than 0.1.49, or none): the
    /// sample is refused before anything is written.
    Unavailable(String),
}
