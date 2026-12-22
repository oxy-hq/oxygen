//! The production [`SemanticReader`]: a stage's measures, read through the workspace's
//! system-mode metric-tree runner ([`WorkspaceSemantics::system_runner`]), the runner decision's
//! series reader reads through. Read-only, and it builds its requests the way that reader does:
//! grouped by `(grain.entity, grain.time @ step)`, the entity key `set`, no row limit.
//!
//! - **Numeric measures** become [`Column::F64`], one read per measure. A NULL value is `None`.
//! - **String dimensions** (`context`, `group`) become [`Column::Str`]: read beside the entity,
//!   the value most of an entity's rows carry, as decision's `attribute` read does.
//! - **Buckets** are local naive times in the stage's timezone (`None` is UTC): each becomes a
//!   step through [`local_to_step`], from its wall clock, never read as UTC. No instant is
//!   needed, so a bucket at a midnight a DST gap skips (America/Santiago) keeps its day.
//! - **Refusals, never missing rows:** a truncated read refuses `Unavailable("truncated")`; so do a
//!   NULL entity or bucket key, an unreadable bucket, and two rows for one `(entity, step)`,
//!   each as `Unavailable` text starting [`DATA_FAULT`]. A score run retries them as before;
//!   the replay gate, which only judges, fails the build on one. No refusal names an entity
//!   key, as a gate stores its text.
//!
//! **Revision:** the runner reads the workspace's *promoted* revision, not `RowQuery::revision`.
//! Accepted: a run's claim loads the promoted definition within the same run.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use oxy_airdynamic::grain::{Grain, grain_of, local_to_step, step_start_utc_us};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use oxy_airdynamic_wire::world::Step;
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_airlayer_compat::{GroupedRows, MetricTreeRunner, SemanticLayer};
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};

/// How every refusal of the data itself starts (module doc): the same read refuses the same
/// way again, so the gate fails on it rather than waits.
pub const DATA_FAULT: &str = "the stage read is malformed";

/// The data itself is wrong: [`DATA_FAULT`], then why.
fn fault(why: impl std::fmt::Display) -> PortError {
    PortError::Unavailable(format!("{DATA_FAULT}: {why}"))
}

/// The row-count measure `oxy-airlayer-compat` injects into every view.
const ROW_COUNT: &str = "__oxy_row_count";

/// Reads a stage's rows through the workspace's semantic model (see the module doc).
pub struct SemanticStageReader {
    db: DatabaseConnection,
    semantics: Arc<dyn WorkspaceSemantics>,
}

impl SemanticStageReader {
    pub fn new(db: DatabaseConnection, semantics: Arc<dyn WorkspaceSemantics>) -> Self {
        Self { db, semantics }
    }
}

type Key = (Arc<str>, i64);

fn unavailable(e: impl std::fmt::Display) -> PortError {
    PortError::Unavailable(e.to_string())
}

#[async_trait::async_trait]
impl SemanticReader for SemanticStageReader {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError> {
        if q.from > q.to {
            return Ok(StageRows::default());
        }
        let grain = grain_of(&q.grain).map_err(|e| PortError::Refused(e.to_string()))?;
        let runner = (self.semantics.system_runner(&self.db, q.workspace_id).await)
            .map_err(PortError::Unavailable)?;
        let layer = runner.load_layer().await.map_err(unavailable)?;
        let read = StageRead {
            runner: &*runner,
            q,
            grain,
        };
        let (mut numeric, mut strings) = (BTreeMap::new(), BTreeMap::new());
        for name in &q.measures {
            if is_dimension(&layer, name)? {
                strings.insert(name.clone(), read.attribute(name).await?);
            } else {
                numeric.insert(name.clone(), read.measure(name).await?);
            }
        }
        Ok(assemble(numeric, strings))
    }
}

/// Whether `name` (`view.member`) is a dimension of its view; `false` for a measure.
fn is_dimension(layer: &SemanticLayer, name: &str) -> Result<bool, PortError> {
    let refused = || PortError::Refused(format!("`{name}` is not a semantic measure or dimension"));
    let (view, member) = name.split_once('.').ok_or_else(refused)?;
    let v = (layer.views.iter())
        .find(|v| v.name == view)
        .ok_or_else(refused)?;
    if v.dimensions.iter().any(|d| d.name == member) {
        return Ok(true);
    }
    match v.measures_list().iter().any(|m| m.name == member) {
        true => Ok(false),
        false => Err(refused()),
    }
}

/// One stage read: the query, its grain, and the runner it goes through.
struct StageRead<'a> {
    runner: &'a dyn MetricTreeRunner,
    q: &'a RowQuery,
    grain: Grain,
}

impl StageRead<'_> {
    async fn grouped(
        &self,
        request: Value,
        keys: Vec<String>,
        timezone: Option<String>,
    ) -> Result<GroupedRows, PortError> {
        let request: QueryRequest = serde_json::from_value(request).map_err(unavailable)?;
        let got = (self
            .runner
            .run_query_grouped_checked(request, keys, timezone)
            .await)
            .map_err(unavailable)?;
        match got.truncated {
            true => Err(unavailable("truncated")),
            false => Ok(got),
        }
    }

    /// `measure` per `(entity, step)` over the query's window.
    async fn measure(&self, measure: &str) -> Result<BTreeMap<Key, Option<f64>>, PortError> {
        let (entity, time) = (&self.q.grain.entity, &self.q.grain.time);
        let granularity = granularity(self.grain.step);
        let request = json!({
            "measures": [measure],
            "dimensions": [entity],
            "time_dimensions": [{
                "dimension": time,
                "granularity": granularity,
                "date_range": self.date_range(),
            }],
            "filters": [{ "member": entity, "operator": "set" }],
            "limit": oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT,
        });
        let keys = vec![entity.clone(), format!("{time}.{granularity}")];
        let rows = self
            .grouped(request, keys, self.q.grain.timezone.clone())
            .await?;
        let mut out = BTreeMap::new();
        for (key, value) in rows.rows {
            let [entity, bucket]: [Option<String>; 2] = key
                .try_into()
                .map_err(|_| fault("a row of the wrong width"))?;
            let t = self.step_of(&required(bucket, "bucket")?)?;
            // Padding the runner fetched around the window.
            if !(self.q.from..=self.q.to).contains(&t) {
                continue;
            }
            let entity: Arc<str> = Arc::from(required(entity, "entity")?);
            if out.insert((entity.clone(), t), value).is_some() {
                return Err(fault(format!(
                    "`{measure}` has two rows for one entity at step {t}"
                )));
            }
        }
        Ok(out)
    }

    /// `attribute` per entity: the value most of its rows carry (ties go to the smaller value).
    async fn attribute(
        &self,
        attribute: &str,
    ) -> Result<BTreeMap<Arc<str>, Option<Arc<str>>>, PortError> {
        let entity = &self.q.grain.entity;
        let view = attribute.split_once('.').map_or(attribute, |(v, _)| v);
        let request = json!({
            "measures": [format!("{view}.{ROW_COUNT}")],
            "dimensions": [entity, attribute],
            "filters": [{ "member": entity, "operator": "set" }],
            "limit": oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT,
        });
        let keys = vec![entity.clone(), attribute.to_string()];
        let rows = self.grouped(request, keys, None).await?;
        let mut best: BTreeMap<Arc<str>, (f64, Option<Arc<str>>)> = BTreeMap::new();
        for (key, n) in rows.rows {
            let [entity, value]: [Option<String>; 2] = key
                .try_into()
                .map_err(|_| fault("a row of the wrong width"))?;
            let entity: Arc<str> = Arc::from(required(entity, "entity")?);
            let (n, value) = (n.unwrap_or(0.0), value.map(Arc::from));
            let at = best.entry(entity).or_insert((f64::MIN, None));
            if n > at.0 || (n == at.0 && wins_tie(&value, &at.1)) {
                *at = (n, value);
            }
        }
        Ok(best.into_iter().map(|(e, (_, v))| (e, v)).collect())
    }

    /// The window as airlayer's inclusive `date_range` of local dates: from the first step's
    /// day through the day after the one the step after the window starts on. airlayer
    /// compares `col <= end`, and a plain date reads as that day's midnight, so a tighter end
    /// drops the rows of a window that ends mid-day (an hour grain) on a timestamp column.
    /// The extra rows are dropped by step. Dates, not timestamps, so the runner can pad a
    /// non-UTC range.
    fn date_range(&self) -> Value {
        let g = &self.grain;
        let start = step_start_utc_us(g, self.q.from);
        let end = step_start_utc_us(g, self.q.to.saturating_add(1));
        let end = local_date(g, end) + Duration::days(1);
        json!([local_date(g, start).to_string(), end.to_string()])
    }

    /// A bucket, a local naive time in the stage's timezone, as a step.
    fn step_of(&self, bucket: &str) -> Result<i64, PortError> {
        let local =
            parse_bucket(bucket).ok_or_else(|| fault(format!("unreadable bucket `{bucket}`")))?;
        Ok(local_to_step(&self.grain, local))
    }
}

/// On equal row counts a value beats NULL, then the smaller value wins, so the pick is
/// deterministic.
fn wins_tie(new: &Option<Arc<str>>, old: &Option<Arc<str>>) -> bool {
    match (new, old) {
        (Some(_), None) => true,
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

fn granularity(step: Step) -> &'static str {
    match step {
        Step::Hour => "hour",
        Step::Day => "day",
        Step::Week => "week",
    }
}

fn required(v: Option<String>, what: &str) -> Result<String, PortError> {
    v.ok_or_else(|| fault(format!("a row with a NULL {what}")))
}

fn local_date(g: &Grain, utc_us: i64) -> NaiveDate {
    let utc = chrono::DateTime::from_timestamp_micros(utc_us).unwrap_or_default();
    utc.with_timezone(&g.tz).date_naive()
}

/// A bucket as the runner writes it: a date, or a timestamp with a space or a `T`. A
/// zone-suffixed one is not a local time, so it is not read.
fn parse_bucket(s: &str) -> Option<NaiveDateTime> {
    let formats = ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"];
    (formats.iter())
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
        })
}

/// Rows at every `(entity, step)` a numeric measure has, sorted; a measure without a value
/// there is `None`, and a string column carries its entity's value on each of its rows.
fn assemble(
    numeric: BTreeMap<String, BTreeMap<Key, Option<f64>>>,
    strings: BTreeMap<String, BTreeMap<Arc<str>, Option<Arc<str>>>>,
) -> StageRows {
    let keys: BTreeSet<&Key> = numeric.values().flat_map(|m| m.keys()).collect();
    let mut columns: BTreeMap<String, Column> = (numeric.iter())
        .map(|(name, m)| {
            let values = keys.iter().map(|k| m.get(*k).copied().flatten());
            (name.clone(), Column::F64(values.collect()))
        })
        .collect();
    for (name, m) in &strings {
        let values = keys.iter().map(|(e, _)| m.get(e).cloned().flatten());
        columns.insert(name.clone(), Column::Str(values.collect()));
    }
    StageRows {
        entity: keys.iter().map(|(e, _)| e.clone()).collect(),
        t: keys.iter().map(|(_, t)| *t).collect(),
        columns,
    }
}
