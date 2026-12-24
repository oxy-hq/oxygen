//! The agent's `context:` for a react run, read once.
//!
//! A start resolves the globs before it builds the connectors (the agent's
//! databases come from them) and hands the result on in
//! `BuildContext::resolved_context`, so the serve check and the build read
//! it rather than globbing and reading the files again. The globbing, the
//! file reads and the catalog compile run on a blocking thread.
//!
//! A root materialised from a compiled revision (`ContextRoot::revision`)
//! never changes, so what is read from it is also kept per revision in a
//! small process cache ([`CAPACITY`] entries each, least recently used out
//! first): the next run of the agent on that revision skips the reads and the
//! compile. A working copy (no revision) can change between runs, so nothing
//! read from one outlives its run.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use agentic_analytics::SemanticCatalog;
use agentic_analytics::airlayer_compat::build_dialect_map;
use agentic_analytics::config::{AgentConfig, BuildContext, ConfigError, ResolvedContext};
use agentic_analytics::react::WorkspaceFiles;
use agentic_core::hub_task::spawn_blocking_with_hub;
use oxy_airlayer_compat::DatasourceDialectMap;
use uuid::Uuid;

use crate::react_config::default_connector;
use crate::react_refusal::NO_VIEWS;

/// How many entries each per-revision cache keeps.
const CAPACITY: usize = 16;

/// The agent's `context:` as one run read it.
#[derive(Clone, Default)]
pub(crate) struct ContextScan {
    /// The compiled revision it was read from; `None` for a working copy.
    pub revision: Option<Uuid>,
    /// `None` when the globs did not resolve: each reader then resolves
    /// them itself and reports its own error, as before.
    pub resolved: Option<Arc<ResolvedContext>>,
}

impl ContextScan {
    /// Resolves `config`'s `context:` under `base_dir` on a blocking thread,
    /// or takes it from the cache when `revision` names a compiled one.
    pub(crate) async fn read(
        config: &AgentConfig,
        base_dir: &Path,
        revision: Option<Uuid>,
    ) -> Self {
        let key = revision.map(|revision| ScanKey {
            revision,
            base_dir: base_dir.to_path_buf(),
            globs: config.context.clone(),
        });
        let cached = key.as_ref().and_then(|k| SCANS.get(k));
        if cached.is_some() {
            return Self {
                revision,
                resolved: cached,
            };
        }
        let (globs, dir) = (config.context.clone(), base_dir.to_path_buf());
        let resolved = spawn_blocking_with_hub(move || ResolvedContext::resolve(&globs, &dir))
            .await
            .ok()
            .and_then(Result::ok)
            .map(Arc::new);
        if let (Some(key), Some(resolved)) = (key, &resolved) {
            SCANS.put(key, resolved.clone());
        }
        Self { revision, resolved }
    }

    /// Hands the scan to the checks and the build.
    pub(crate) fn onto(self, ctx: &mut BuildContext) {
        ctx.resolved_context = self.resolved;
        ctx.context_revision = self.revision;
    }
}

/// The context `ctx` carries, else resolved now (a caller that did not scan).
pub(crate) fn resolved(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<Arc<ResolvedContext>, ConfigError> {
    match &ctx.resolved_context {
        Some(resolved) => Ok(resolved.clone()),
        None => config.resolve_context(base_dir).map(Arc::new),
    }
}

/// The semantic catalog over `semantic_files`, compiled with `dialects`.
/// `None` when there is no semantic file.
pub(crate) fn catalog_of(
    semantic_files: &[PathBuf],
    dialects: DatasourceDialectMap,
) -> Result<Option<Arc<SemanticCatalog>>, ConfigError> {
    if semantic_files.is_empty() {
        return Ok(None);
    }
    let catalog = SemanticCatalog::load_files(semantic_files, dialects)
        .map_err(ConfigError::SemanticError)?;
    Ok(Some(Arc::new(catalog)))
}

/// What a react build reads from the agent's context.
#[derive(Clone)]
pub(crate) struct Loaded {
    /// `None` when the globs reach no semantic file.
    pub catalog: Option<Arc<SemanticCatalog>>,
    /// The snapshot `search` and `read` serve.
    pub files: Arc<WorkspaceFiles>,
}

/// The catalog and the files, read on a blocking thread, or from the cache
/// when `ctx.context_revision` names a compiled revision. The errors, and
/// their order, are the build's: the context or the catalog (`failed to
/// build agentic solver`), then [`NO_VIEWS`], then the files.
pub(crate) async fn load(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<Loaded, String> {
    let key = ctx
        .context_revision
        .map(|revision| LoadKey::of(revision, config, ctx, base_dir));
    let loaded = match key.as_ref().and_then(|k| LOADS.get(k)) {
        Some(cached) => cached,
        None => {
            let job = LoadJob::of(config, ctx, base_dir);
            let read = spawn_blocking_with_hub(move || job.run()).await;
            let loaded = read.map_err(|e| solver_failed(&e))??;
            if let Some(key) = key {
                LOADS.put(key, loaded.clone());
            }
            loaded
        }
    };
    if config.semantic_only && loaded.catalog.is_none() {
        return Err(NO_VIEWS.into());
    }
    Ok(loaded)
}

/// How the build words a failure to read the context or compile the catalog.
fn solver_failed(e: &dyn std::fmt::Display) -> String {
    format!("failed to build agentic solver: {e}")
}

/// [`load`]'s reads, owned for the blocking thread.
struct LoadJob {
    resolved: Option<Arc<ResolvedContext>>,
    globs: Vec<String>,
    base_dir: PathBuf,
    dialects: DatasourceDialectMap,
    docs: Option<Vec<String>>,
    semantic_only: bool,
}

impl LoadJob {
    fn of(config: &AgentConfig, ctx: &BuildContext, base_dir: &Path) -> Self {
        Self {
            resolved: ctx.resolved_context.clone(),
            globs: config.context.clone(),
            base_dir: base_dir.to_path_buf(),
            dialects: build_dialect_map(&ctx.extra_connectors, &default_connector(ctx)),
            docs: ctx.domain_docs.clone(),
            semantic_only: config.semantic_only,
        }
    }

    fn run(self) -> Result<Loaded, String> {
        let resolved = match self.resolved {
            Some(resolved) => resolved,
            None => Arc::new(
                ResolvedContext::resolve(&self.globs, &self.base_dir)
                    .map_err(|e| solver_failed(&e))?,
            ),
        };
        let catalog =
            catalog_of(&resolved.semantic_files, self.dialects).map_err(|e| solver_failed(&e))?;
        if self.semantic_only && catalog.is_none() {
            return Err(NO_VIEWS.into());
        }
        let docs = self.docs.as_deref();
        let files = WorkspaceFiles::load_matched(&self.base_dir, &resolved.matched, docs)
            .map_err(|e| format!("failed to read the agent's context files: {e}"))?;
        Ok(Loaded {
            catalog,
            files: Arc::new(files),
        })
    }
}

/// What a scan of one compiled revision is a function of.
#[derive(PartialEq)]
struct ScanKey {
    revision: Uuid,
    base_dir: PathBuf,
    globs: Vec<String>,
}

/// What a load from one compiled revision is a function of: the scan, the
/// dialect map (each database's name and dialect, and the default), and the
/// host's documents.
#[derive(PartialEq)]
struct LoadKey {
    scan: ScanKey,
    dialects: Vec<(String, String)>,
    default: String,
    docs: Option<Vec<String>>,
}

impl LoadKey {
    fn of(revision: Uuid, config: &AgentConfig, ctx: &BuildContext, base_dir: &Path) -> Self {
        let mut dialects: Vec<(String, String)> = ctx
            .extra_connectors
            .iter()
            .map(|(name, c)| (name.clone(), c.dialect().to_string()))
            .collect();
        dialects.sort_unstable();
        Self {
            scan: ScanKey {
                revision,
                base_dir: base_dir.to_path_buf(),
                globs: config.context.clone(),
            },
            dialects,
            default: default_connector(ctx),
            docs: ctx.domain_docs.clone(),
        }
    }
}

static SCANS: Memo<ScanKey, Arc<ResolvedContext>> = Memo::new();
static LOADS: Memo<LoadKey, Loaded> = Memo::new();

/// A small least-recently-used map, searched in order: [`CAPACITY`] is small
/// enough that a scan beats hashing keys this size.
struct Memo<K, V>(Mutex<VecDeque<(K, V)>>);

impl<K: PartialEq, V: Clone> Memo<K, V> {
    const fn new() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }

    fn get(&self, key: &K) -> Option<V> {
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = entries.iter().position(|(k, _)| k == key)?;
        let entry = entries.remove(at)?;
        let value = entry.1.clone();
        entries.push_back(entry);
        Some(value)
    }

    fn put(&self, key: K, value: V) {
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|(k, _)| *k != key);
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back((key, value));
    }
}

#[cfg(test)]
#[path = "react_context_tests.rs"]
mod tests;
