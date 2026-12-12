//! **Test stand-in; never wired into the server.** In-process DuckDB standing
//! in for the workspace's Airhouse behind every preview port at once
//! (`agentic_connector::preview_airhouse::PreviewAirhousePorts`): the
//! batches a preview run sends, the schemas its registry creates
//! ([`oxy_previews::ddl_duckdb::DuckDbPreviewDdl`], the same fixed statements
//! production sends, through the same registry call as
//! [`crate::airhouse_ports::WorkspaceAirhouse`]), the sources guard, and the
//! two "can this Airhouse confine a Writer?" answers, which a test sets.
//!
//! It is compiled into the library (the platform integration tests drive whole
//! runs over it, and this crate has no test-only feature), hidden from the
//! docs, and kept out of the server by
//! `tests::the_duckdb_stand_in_is_never_wired_into_the_server`, a source scan
//! of this crate, the workspace runtime, `oxy-server` and every surface. It
//! lived in `oxy-app` until 2026-11-22 (`server::previews`), then in
//! `oxy-workspace-runtime` until depth E4 (2026-11-29), which moved it here
//! with the production port, so that crate does not depend on `oxy-previews`.
//!
//! The rewrite, the verifier, the registry, copy-on-write and the shadow map
//! all run for real against it; only the credential fence (Airhouse's own
//! `write_schemas` enforcement) is not modelled. Batches share one
//! connection, so they run one after another, as the tests drive them.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agentic_connector::preview_airhouse::{
    Lease, PipelineWriter, PreviewAirhouseBackend, PreviewAirhousePorts, PreviewSchemas,
    SandboxRefusal, Scope, Use, Writers,
};
use agentic_connector::{ConnectorError, DatabaseConnector, DuckDbConnector};
use agentic_runtime::preview_sample::SandboxSource;
use airhouse::preview_sql::PreviewNamespace;
use async_trait::async_trait;
use oxy_previews::ddl_duckdb::DuckDbPreviewDdl;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::airhouse_ports::{RegistrySchemas, check_sandbox};

/// What an Airhouse older than 0.1.49 answers, standing in.
pub const OLD_AIRHOUSE: &str =
    "this Airhouse cannot confine a Writer to named schemas (stand-in for airhouse 0.1.48)";

/// What a mint whose `write_schemas` echo came back wrong answers, standing in.
pub const UNCONFINED_ECHO: &str =
    "Airhouse did not confine this preview Writer (stand-in for an echo that does not match)";

pub struct DuckDbAirhouse {
    ddl: Arc<Mutex<duckdb::Connection>>,
    connector: Arc<dyn DatabaseConnector>,
    /// What the capabilities probe answers.
    deployment: Writers,
    /// What minting the step's exact-scope Writer answers.
    confine: Writers,
    /// Writer checkouts still to fail (a connection that drops), then none.
    failing_writes: Arc<AtomicUsize>,
}

impl DuckDbAirhouse {
    /// An Airhouse that confines preview Writers (0.1.49 and later), over the
    /// database `conn` is open on.
    pub fn new(conn: Arc<Mutex<duckdb::Connection>>) -> Result<Self, String> {
        Self::answering(conn, Writers::Confined, Writers::Confined)
    }

    /// One that cannot: every preview write stays held.
    pub fn old(conn: Arc<Mutex<duckdb::Connection>>) -> Result<Self, String> {
        let no = Writers::Unavailable(OLD_AIRHOUSE.into());
        Self::answering(conn, no.clone(), no)
    }

    /// One that says it can, then mints a Writer whose scope echo is wrong.
    pub fn unconfined_echo(conn: Arc<Mutex<duckdb::Connection>>) -> Result<Self, String> {
        let echo = Writers::Unavailable(UNCONFINED_ECHO.into());
        Self::answering(conn, Writers::Confined, echo)
    }

    fn answering(
        conn: Arc<Mutex<duckdb::Connection>>,
        deployment: Writers,
        confine: Writers,
    ) -> Result<Self, String> {
        let batches = conn
            .lock()
            .map_err(|_| "duckdb connection poisoned".to_string())?
            .try_clone()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            ddl: conn,
            connector: Arc::new(DuckDbConnector::new(batches)),
            deployment,
            confine,
            failing_writes: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The next `n` Writer checkouts fail before anything is sent, as a
    /// dropped connection would.
    pub fn with_failing_writes(self, n: usize) -> Self {
        self.failing_writes.store(n, Ordering::SeqCst);
        self
    }

    pub fn shared(self) -> Arc<dyn PreviewAirhousePorts> {
        Arc::new(self)
    }
}

/// Every batch on the one connection.
struct Batches {
    conn: Arc<dyn DatabaseConnector>,
    failing_writes: Arc<AtomicUsize>,
}

#[async_trait]
impl PreviewAirhouseBackend for Batches {
    async fn checkout(&self, scope: &Scope, _usage: Use) -> Result<Lease, ConnectorError> {
        let fail = matches!(scope, Scope::Writer(_))
            && self
                .failing_writes
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
        if fail {
            return Err(ConnectorError::ConnectionError(
                "stand-in: the Writer's connection dropped".into(),
            ));
        }
        Ok(Lease::new(Arc::clone(&self.conn)))
    }
}

#[async_trait]
impl PreviewAirhousePorts for DuckDbAirhouse {
    fn backend(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
    ) -> Arc<dyn PreviewAirhouseBackend> {
        Arc::new(Batches {
            conn: Arc::clone(&self.connector),
            failing_writes: Arc::clone(&self.failing_writes),
        })
    }

    fn schemas(&self, workspace_id: Uuid, ns: &PreviewNamespace) -> Arc<dyn PreviewSchemas> {
        RegistrySchemas::shared(
            workspace_id,
            ns.clone(),
            DuckDbPreviewDdl::new(Arc::clone(&self.ddl), ns.clone()),
        )
    }

    async fn check_sandbox(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        sandbox: &SandboxSource,
    ) -> Result<(), SandboxRefusal> {
        check_sandbox(db, workspace_id, sandbox).await
    }

    async fn deployment_writers(&self) -> Result<Writers, String> {
        Ok(self.deployment.clone())
    }

    async fn confine_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
        _schemas: &[String],
    ) -> Result<Writers, String> {
        Ok(self.confine.clone())
    }

    /// DuckDB's in-memory database is catalog `memory`; like an unconfigured
    /// deployment, the stand-in names none, so catalog-qualified names are
    /// refused.
    fn catalog(&self) -> Option<String> {
        None
    }

    /// Like an Airhouse older than 0.1.49: the stand-in lands no Airway
    /// sample (a test that needs one wraps it and answers its own).
    async fn pipeline_writer(
        &self,
        _workspace_id: Uuid,
        _ns: &PreviewNamespace,
        _schemas: &[String],
    ) -> Result<PipelineWriter, String> {
        Ok(PipelineWriter::Unavailable(
            "this Airhouse lands no Airway samples".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    /// Every directory under `dir` (not `src`, `tests`, `target`, `node_modules`, or
    /// hidden) whose `Cargo.toml` names an `oxy-api-*` package. Keyed on the package
    /// name and walked recursively, so a surface moved under `crates/<domain>/` is
    /// still found: keyed on a directory named `api-*` it would find fewer and pass.
    fn surface_dirs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if !path.is_dir()
                || name.starts_with('.')
                || matches!(name.as_str(), "src" | "tests" | "target" | "node_modules")
            {
                continue;
            }
            let manifest = std::fs::read_to_string(path.join("Cargo.toml")).unwrap_or_default();
            let mut in_package = false;
            let is_surface = manifest.lines().any(|line| {
                let code = line.split('#').next().unwrap_or_default().trim();
                if code.starts_with('[') {
                    in_package = code == "[package]";
                    return false;
                }
                in_package
                    && code.split_once('=').is_some_and(|(key, value)| {
                        key.trim() == "name"
                            && value.trim().trim_matches('"').starts_with("oxy-api-")
                    })
            });
            if is_surface {
                out.push(path.clone());
            }
            surface_dirs(&path, out);
        }
    }

    /// How many `oxy-api-*` surface crates exist today. A floor, not a target.
    const SURFACE_CRATE_FLOOR: usize = 29;

    /// No server code names the stand-in: only this module and test files do,
    /// in the crates that build or serve requests: `oxy-workspace-runtime`,
    /// `oxy-server` and every `api-*` surface (this crate among them). It left
    /// `oxy-app` on 2026-11-22 (W3); the `server::previews::airhouse_duckdb`
    /// re-export went in decompose SHM, the walk of `../app/src` with the crate
    /// in decompose DEL (2026-11-25), and the stand-in came here from the
    /// workspace runtime in depth E4 (2026-11-29).
    #[test]
    fn the_duckdb_stand_in_is_never_wired_into_the_server() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        // The workspace's `crates/`, found by walking up to the root: this crate
        // sits in a domain folder (`crates/previews/api`), so its parent is that
        // folder, not `crates/`.
        let crates = manifest
            .ancestors()
            .find(|d| d.join("Cargo.lock").is_file() && d.join("crates").is_dir())
            .expect("the workspace root is above this crate")
            .join("crates");
        let mut roots = vec![
            crates.join("composition/workspace-runtime/src"),
            crates.join("server/src"),
        ];
        let mut dirs = Vec::new();
        surface_dirs(&crates, &mut dirs);
        let mut surfaces: Vec<_> = dirs
            .into_iter()
            .map(|d| d.join("src"))
            .filter(|p| p.is_dir())
            .collect();
        surfaces.sort();
        // A floor, not a target (29 surface crates today): a walk that stops
        // finding them passes by scanning nothing.
        assert!(
            surfaces.len() >= SURFACE_CRATE_FLOOR,
            "found only {} oxy-api-* surface crates beside {}",
            surfaces.len(),
            manifest.display()
        );
        roots.extend(surfaces);
        let mut offenders = Vec::new();
        let mut scanned = 0usize;
        for src in roots {
            assert!(src.is_dir(), "{} is not readable", src.display());
            visit(&src, &mut |path, text| {
                scanned += 1;
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let test_file = name.ends_with("tests.rs")
                    || path.components().any(|c| c.as_os_str() == "tests");
                let mentions =
                    text.contains("DuckDbAirhouse") || text.contains("airhouse_duckdb::");
                if mentions && !test_file && name != "airhouse_duckdb.rs" {
                    offenders.push(path.display().to_string());
                }
            });
        }
        // ~1,440 files today (this crate, oxy-server and the surfaces).
        assert!(
            scanned > 500,
            "scanned only {scanned} files: the walk broke, and a guard that \
             scans nothing passes"
        );
        assert!(
            offenders.is_empty(),
            "server code uses the stand-in: {offenders:?}"
        );
    }

    fn visit(dir: &std::path::Path, f: &mut dyn FnMut(&std::path::Path, &str)) {
        for entry in std::fs::read_dir(dir).expect("src is readable").flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, f);
            } else if path.extension().is_some_and(|e| e == "rs") {
                f(&path, &std::fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
}
