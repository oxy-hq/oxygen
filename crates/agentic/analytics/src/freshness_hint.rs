//! Ambient data-freshness hint: a compact, runtime-computed line naming each
//! source's data boundary, injected into every LLM call as part of the same
//! uncached dynamic suffix that carries the "Today is ..." date hint.
//!
//! This is the zero-diligence complement to the `check_data_freshness` tool
//! (model-initiated, arbitrary depth) and the `freshness_check` solved rule
//! (post-execution guard): every state already knows how far each source's
//! data extends before writing a token, so recent-edge questions get scoped
//! correctly the first time - including scalar aggregates (YTD totals) whose
//! results carry no dates for the solved rule to inspect.
//!
//! Probes are `MAX(<watermark>)` per view - the same resolution the tool
//! uses (`Catalog::resolve_freshness_target`). Failures are swallowed: the
//! hint is best-effort and must never block the pipeline.
//!
//! Answers are cached process-wide, stale-while-revalidate, so a run never
//! waits on a warehouse round trip it can avoid:
//!
//! - younger than [`HINT_TTL`] (60 s): served as is;
//! - older, up to [`HINT_MAX_AGE`] (15 min): served as is while one refresh
//!   runs in the background, so the line a model sees can be up to 15 minutes
//!   old (the data behind it moves daily or hourly);
//! - older still, or never probed: the run waits for the probe up to
//!   [`COLD_BUDGET`] (1.5 s). If the probe has not answered by then, the run
//!   starts with the last line it has, however old up to [`HINT_LAST_RESORT`]
//!   (24 h), and without the line only when there is none. The probe goes on
//!   and fills the cache for the next run. The last resort is what keeps the
//!   line in a workspace whose runs are further apart than the max age and
//!   whose warehouse is slower than the budget: without it every run there
//!   would miss. An old line understates coverage, never overstates it.
//!
//! The refresh is a small bounded detached task, not queued work: at most
//! one per key at a time, at most [`MAX_HINT_VIEWS`] `MAX()` reads, each
//! abandoned after [`PROBE_LIMIT`], and nothing to retry or keep if the
//! process dies (the next run probes again).
//!
//! Opt-in: only views that DECLARE a freshness contract in `meta:` are
//! included, so a workspace pays nothing (no probes, no tokens) until it
//! flags the views it deems freshness-sensitive. The tool keeps the
//! first-date-dimension fallback for explicit on-demand use.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use agentic_core::connector::DatabaseConnector;
use agentic_core::hub_task::spawn_with_hub;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::catalog::{Catalog, FreshnessTarget};
use crate::connectors::lookup_connector;

/// Maximum number of views named in the hint (declared-contract views only).
const MAX_HINT_VIEWS: usize = 10;
/// How long a computed hint is served before a refresh is started.
const HINT_TTL: Duration = Duration::from_secs(60);
/// How old a hint may be and still be served while it refreshes. Past it, a
/// run waits for the probe as on a cold miss.
const HINT_MAX_AGE: Duration = Duration::from_secs(15 * 60);
/// How old a line may be and still be served when the probe a run waited for
/// did not answer within [`COLD_BUDGET`].
const HINT_LAST_RESORT: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a run waits for a probe when nothing servable is cached.
const COLD_BUDGET: Duration = Duration::from_millis(1500);
/// How long one view's probe may run before it is dropped from the line, so
/// a hung warehouse cannot hold a refresh open.
const PROBE_LIMIT: Duration = Duration::from_secs(10);
/// How many keys the cache holds before it drops the oldest.
const MAX_KEYS: usize = 512;

/// A computed hint: `None` when no probe produced a line.
type Answer = Option<String>;

/// One key's cache entry.
#[derive(Default)]
struct Entry {
    /// The last finished probe's answer, and when it finished.
    value: Option<(Instant, Answer)>,
    /// The probe running for this key, if one is: it sends `Some(answer)`
    /// when it finishes.
    running: Option<watch::Receiver<Option<Answer>>>,
}

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A probe a run has to wait on, and what to serve if it does not answer in
/// time.
struct Waiting {
    running: watch::Receiver<Option<Answer>>,
    /// The last answer, when it is younger than [`HINT_LAST_RESORT`].
    last: Answer,
}

/// What a probe reads: the targets and the connectors to read them on.
struct Probe {
    targets: Vec<FreshnessTarget>,
    connectors: HashMap<String, Arc<dyn DatabaseConnector>>,
    default_connector: String,
}

/// Compute the freshness hint for this catalog/connector set, or serve a
/// cached one (see the module doc for how stale, and how long a run waits).
/// Returns `None` when no view has a resolvable freshness target, every probe
/// fails, or a cold probe has not answered within [`COLD_BUDGET`] and no line
/// younger than [`HINT_LAST_RESORT`] is held.
pub async fn compute_freshness_hint(
    workspace_key: &str,
    catalog: &dyn Catalog,
    connectors: &HashMap<String, Arc<dyn DatabaseConnector>>,
    default_connector: &str,
) -> Option<String> {
    let targets = hint_targets(catalog);
    if targets.is_empty() {
        return None;
    }
    let key = cache_key(workspace_key, default_connector, connectors, &targets);
    let probe = Probe {
        targets,
        connectors: connectors.clone(),
        default_connector: default_connector.to_string(),
    };
    match consult(key, probe, Instant::now()) {
        Ok(served) => served,
        Err(Waiting { mut running, last }) => {
            let finished = running.wait_for(Option::is_some);
            match tokio::time::timeout(COLD_BUDGET, finished).await {
                Ok(Ok(answer)) => answer.clone().flatten(),
                _ => last,
            }
        }
    }
}

/// The views the hint names, in view order.
fn hint_targets(catalog: &dyn Catalog) -> Vec<FreshnessTarget> {
    // Ambient hint = opt-in via a DECLARED meta contract only. The tool keeps
    // resolve_freshness_target's first-date-dimension fallback for explicit
    // on-demand use, but the always-on hint holds itself to a higher bar: a
    // workspace pays nothing (no probes, no tokens) until it declares
    // freshness_watermark_column on the views it deems freshness-sensitive,
    // and every line the model sees then carries real cadence context.
    let mut targets: Vec<_> = catalog
        .table_names()
        .iter()
        .filter_map(|n| catalog.resolve_freshness_target(n))
        .filter(|t| t.declared)
        // A `sql:` view names no relation to read MAX(watermark) from, and
        // running its whole SQL once per chat to find one date is not a cost
        // this best-effort line may take. Skipped before the cap, so the cap
        // spends its slots on views it can measure.
        .filter(|t| !t.sql_defined)
        .collect();
    targets.sort_by(|a, b| a.view.cmp(&b.view));
    targets.dedup_by(|a, b| a.view == b.view);
    targets.truncate(MAX_HINT_VIEWS);
    targets
}

/// The cache key: the workspace, the connectors (name and dialect), and each
/// target's view, relation, watermark and cadence, so two workspaces, or two
/// models of one, never share a line, and a changed model misses.
fn cache_key(
    workspace_key: &str,
    default_connector: &str,
    connectors: &HashMap<String, Arc<dyn DatabaseConnector>>,
    targets: &[FreshnessTarget],
) -> String {
    let mut databases: Vec<String> = connectors
        .iter()
        .map(|(name, c)| format!("{name}={}", c.dialect()))
        .collect();
    databases.sort_unstable();
    let views: Vec<String> = targets
        .iter()
        .map(|t| {
            let source = t.datasource.as_deref().unwrap_or("");
            let cadence = t.expected_cadence.as_deref().unwrap_or("");
            format!(
                "{}@{source}:{}:{}:{cadence}",
                t.view, t.table, t.watermark_expr
            )
        })
        .collect();
    format!(
        "{workspace_key}|{default_connector}|{}|{}",
        databases.join(","),
        views.join(",")
    )
}

/// The cached answer to serve for `key` at `now`, or (`Err`) the probe to
/// wait on. Starts `probe` in the background when the answer is missing or
/// older than [`HINT_TTL`] and none runs for the key; a probe whose task died
/// before answering is replaced.
fn consult(key: String, probe: Probe, now: Instant) -> Result<Answer, Waiting> {
    let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
    if !cache.contains_key(&key) {
        make_room(&mut cache, now);
    }
    let entry = cache.entry(key.clone()).or_default();
    let age = |at: &Instant| now.saturating_duration_since(*at);
    if let Some((_, answer)) = entry.value.as_ref().filter(|(at, _)| age(at) < HINT_TTL) {
        return Ok(answer.clone());
    }
    if entry
        .running
        .as_ref()
        .is_some_and(|r| r.has_changed().is_err())
    {
        entry.running = None;
    }
    let running = entry
        .running
        .get_or_insert_with(|| start_refresh(key, probe))
        .clone();
    match entry.value.as_ref() {
        Some((at, answer)) if age(at) < HINT_MAX_AGE => Ok(answer.clone()),
        held => Err(Waiting {
            running,
            last: held
                .filter(|(at, _)| age(at) < HINT_LAST_RESORT)
                .and_then(|(_, answer)| answer.clone()),
        }),
    }
}

/// Drops the entries past [`HINT_LAST_RESORT`] with no probe running, and, if
/// the cache is still full, the oldest idle one.
fn make_room(cache: &mut HashMap<String, Entry>, now: Instant) {
    if cache.len() < MAX_KEYS {
        return;
    }
    let servable = |e: &Entry| {
        e.value
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < HINT_LAST_RESORT)
    };
    cache.retain(|_, e| e.running.is_some() || servable(e));
    let oldest = cache
        .iter()
        .filter(|(_, e)| e.running.is_none())
        .min_by_key(|(_, e)| e.value.as_ref().map(|(at, _)| *at))
        .map(|(k, _)| k.clone());
    if let (true, Some(oldest)) = (cache.len() >= MAX_KEYS, oldest) {
        cache.remove(&oldest);
    }
}

/// Runs `probe` on its own task: the answer goes into the cache under `key`
/// and to everyone waiting on the returned receiver.
fn start_refresh(key: String, probe: Probe) -> watch::Receiver<Option<Answer>> {
    let (tx, rx) = watch::channel(None);
    spawn_with_hub(async move {
        let answer = probe.run().await;
        let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
        let entry = cache.entry(key).or_default();
        entry.value = Some((Instant::now(), answer.clone()));
        entry.running = None;
        drop(cache);
        let _ = tx.send(Some(answer));
    });
    rx
}

impl Probe {
    /// Reads every target at once and joins the lines that answered.
    async fn run(self) -> Answer {
        let reads = self.targets.iter().map(|t| async {
            let read = self.read(t);
            tokio::time::timeout(PROBE_LIMIT, read).await.ok().flatten()
        });
        let lines: Vec<String> = futures::future::join_all(reads)
            .await
            .into_iter()
            .flatten()
            .collect();
        (!lines.is_empty()).then(|| format!("Data coverage: {}.", lines.join("; ")))
    }

    /// One view's line, or `None` when it cannot be measured.
    async fn read(&self, t: &FreshnessTarget) -> Option<String> {
        // Skip the view rather than substitute the default. This probe's
        // result becomes an ambient "data through <date>" line the model
        // quotes to the user as fact, so measuring it on the wrong engine
        // is worse than not measuring it: a MAX(watermark) from a
        // different warehouse is a confident wrong date. Best-effort, so
        // dropping one view is the right failure -- the hint just omits it.
        let connector = match t.datasource.as_deref() {
            Some(name) => match lookup_connector(&self.connectors, name).map(|(_, c)| c) {
                Some(connector) => connector,
                None => {
                    tracing::warn!(
                        view = %t.view,
                        datasource = name,
                        "skipping freshness probe: the view's datasource is not \
                         registered for this agent"
                    );
                    return None;
                }
            },
            None => lookup_connector(&self.connectors, &self.default_connector).map(|(_, c)| c)?,
        };
        let table_sql = crate::catalog::relation::quote_relation(&t.table);
        let sql = format!("SELECT MAX({}) FROM {table_sql}", t.watermark_expr);
        let res = connector.execute_query(&sql, 1).await.ok()?;
        let cell = res.result.rows.first().and_then(|row| row.0.first())?;
        let through = through(cell)?;
        match &t.expected_cadence {
            Some(c) => Some(format!("{} through {through} ({c})", t.view)),
            None => Some(format!("{} through {through}", t.view)),
        }
    }
}

/// The date a `MAX(watermark)` cell names: a text's first ten characters, or
/// a `yyyymmdd` number.
fn through(cell: &agentic_core::result::CellValue) -> Option<String> {
    match cell {
        agentic_core::result::CellValue::Text(s) => Some(s.get(..10)?.to_string()),
        agentic_core::result::CellValue::Number(n) => {
            let n = *n as i64;
            if !(19000101..=29991231).contains(&n) {
                return None;
            }
            Some(format!(
                "{:04}-{:02}-{:02}",
                n / 10000,
                (n / 100) % 100,
                n % 100
            ))
        }
        agentic_core::result::CellValue::Null => None,
    }
}

#[cfg(test)]
#[path = "freshness_hint_tests.rs"]
mod tests;
