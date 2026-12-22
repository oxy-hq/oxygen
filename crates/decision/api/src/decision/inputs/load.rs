//! The production [`SeriesReader`]: grouped queries through the workspace's system-mode
//! metric-tree runner over the promoted revision, as the entity lister reads (ruling R-a5:
//! a run reads as the app, whoever started it). Read-only.
//!
//! **[format]** A bare `entity_key`, `time_dimension` or `group_by` is a member of the
//! measure's view. `fit_only_when` names a segment of that view, else a boolean dimension
//! (true where it holds).

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_airlayer_compat::schema::models::DriverForm;
use oxy_decision::entities::qualify;
use oxy_decision::spec::StepUnit;
use sea_orm::DatabaseConnection;
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use uuid::Uuid;

use super::super::entities::ROW_COUNT;
use super::{DriverSlope, SeriesReader, SeriesReaders};

pub struct SemanticSeriesReader {
    db: DatabaseConnection,
    ports: oxy_surface_core::decision_ports::DecisionPorts,
    workspace_id: Uuid,
    runner: OnceCell<(Arc<dyn MetricTreeRunner>, SemanticLayer)>,
}

/// Readers for runs, one per workspace.
pub fn semantic(
    db: DatabaseConnection,
    ports: oxy_surface_core::decision_ports::DecisionPorts,
) -> SeriesReaders {
    Arc::new(move |workspace_id| {
        Box::new(SemanticSeriesReader {
            db: db.clone(),
            ports: ports.clone(),
            workspace_id,
            runner: OnceCell::new(),
        })
    })
}

fn view_of(measure: &str) -> Result<&str, String> {
    (measure.split_once('.').map(|(v, _)| v))
        .ok_or_else(|| format!("`{measure}` is not a `view.measure` name"))
}

fn grain(unit: StepUnit) -> &'static str {
    match unit {
        StepUnit::Hour => "hour",
        StepUnit::Day => "day",
        StepUnit::Week => "week",
    }
}

/// `[start, end)` as airlayer's inclusive `date_range`.
fn date_range(unit: StepUnit, (start, end): (NaiveDateTime, NaiveDateTime)) -> Value {
    match unit {
        StepUnit::Hour => {
            let last = end - Duration::seconds(1);
            json!([
                start.format("%Y-%m-%dT%H:%M:%S").to_string(),
                last.format("%Y-%m-%dT%H:%M:%S").to_string()
            ])
        }
        _ => {
            let last = (end - Duration::days(1)).date();
            json!([start.date().to_string(), last.to_string()])
        }
    }
}

/// A bucket as the runner writes it: a date, or a timestamp with or without `T`/zone.
pub fn parse_bucket(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim().trim_matches('"');
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.naive_utc());
    }
    let formats = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ];
    (formats.iter())
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| {
            let date = s.get(..10)?;
            NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// `filter` as the request's segments, or a filter on a boolean dimension.
fn condition(layer: &SemanticLayer, view: &str, filter: &str) -> Result<(Value, Value), String> {
    let (owner, name) = filter.split_once('.').unwrap_or((view, filter));
    let v = (layer.views.iter())
        .find(|v| v.name == owner)
        .ok_or_else(|| format!("`{owner}` is not a semantic view"))?;
    let member = format!("{owner}.{name}");
    if v.segments.iter().any(|s| s.name == name) {
        return Ok((json!([member]), json!([])));
    }
    if v.dimensions.iter().any(|d| d.name == name) {
        let f = json!([{ "member": member, "operator": "equals", "values": ["true"] }]);
        return Ok((json!([]), f));
    }
    Err(format!(
        "`{filter}` is neither a segment nor a dimension of `{owner}`"
    ))
}

impl SemanticSeriesReader {
    async fn runner(&self) -> Result<&(Arc<dyn MetricTreeRunner>, SemanticLayer), String> {
        self.runner
            .get_or_try_init(|| async {
                let runner = (self.ports.semantics)
                    .system_runner(&self.db, self.workspace_id)
                    .await?;
                let layer = (runner.load_layer().await)
                    .map_err(|e| format!("loading the semantic model: {e}"))?;
                Ok((runner, layer))
            })
            .await
    }

    async fn grouped(
        &self,
        request: Value,
        keys: Vec<String>,
    ) -> Result<Vec<(Vec<String>, f64)>, String> {
        let (runner, _) = self.runner().await?;
        let request: QueryRequest = serde_json::from_value(request).map_err(|e| e.to_string())?;
        runner
            .run_query_grouped(request, keys)
            .await
            .map_err(|e| e.to_string())
    }
}

#[async_trait]
impl SeriesReader for SemanticSeriesReader {
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        let SeriesQuery {
            measure,
            time_dimension,
            entity_key,
            granularity,
            period,
            filter,
        } = q;
        let view = view_of(measure)?;
        let (key, td) = (qualify(view, entity_key), qualify(view, time_dimension));
        let (segments, mut filters) = match filter {
            Some(f) => condition(&self.runner().await?.1, view, f)?,
            None => (json!([]), json!([])),
        };
        if let Some(fs) = filters.as_array_mut() {
            fs.push(json!({ "member": key, "operator": "set" }));
        }
        let request = json!({
            "measures": [measure],
            "dimensions": [key],
            "time_dimensions": [{
                "dimension": td,
                "granularity": grain(granularity),
                "date_range": date_range(granularity, period),
            }],
            "filters": filters,
            "segments": segments,
            "limit": oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT,
        });
        let bucket = format!("{td}.{}", grain(granularity));
        let rows = self.grouped(request, vec![key, bucket]).await?;
        let mut out: BTreeMap<String, Vec<(NaiveDateTime, f64)>> = BTreeMap::new();
        for (mut k, value) in rows {
            let (Some(t), Some(entity)) = (k.pop(), k.pop()) else {
                continue;
            };
            let t = parse_bucket(&t).ok_or_else(|| format!("unreadable bucket `{t}`"))?;
            out.entry(entity).or_default().push((t, value));
        }
        out.values_mut()
            .for_each(|rows| rows.sort_by_key(|(t, _)| *t));
        Ok(out)
    }

    async fn attribute(
        &self,
        measure: &str,
        entity_key: &str,
        attribute: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        let view = view_of(measure)?;
        let (key, attr) = (qualify(view, entity_key), qualify(view, attribute));
        let request = json!({
            "measures": [format!("{view}.{ROW_COUNT}")],
            "dimensions": [key, attr],
            "filters": [{ "member": key, "operator": "set" }],
            "limit": oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT,
        });
        let rows = self.grouped(request, vec![key, attr]).await?;
        // An entity seen under several values pools by the one most of its rows carry.
        let mut best: BTreeMap<String, (f64, String)> = BTreeMap::new();
        for (k, n) in rows {
            let [entity, value]: [String; 2] = k.try_into().map_err(|_| "a malformed row")?;
            let at = best.entry(entity).or_insert((f64::MIN, String::new()));
            if n > at.0 {
                *at = (n, value);
            }
        }
        Ok(best.into_iter().map(|(e, (_, v))| (e, v)).collect())
    }

    async fn driver_slope(
        &self,
        target: &str,
        driver: &str,
    ) -> Result<Option<DriverSlope>, String> {
        let (view, name) = (target.split_once('.'))
            .ok_or_else(|| format!("`{target}` is not a `view.measure` name"))?;
        let layer = &self.runner().await?.1;
        let v = (layer.views.iter())
            .find(|v| v.name == view)
            .ok_or_else(|| format!("`{view}` is not a semantic view"))?;
        let m = (v.measures_list().iter())
            .find(|m| m.name == name)
            .ok_or_else(|| format!("`{target}` is not a measure"))?;
        let Some(d) = (m.drivers.iter().flatten()).find(|d| d.measure == driver) else {
            return Ok(None);
        };
        Ok(Some(DriverSlope {
            coefficient: d.coefficient,
            linear: d.coefficients.is_none() && matches!(d.form, None | Some(DriverForm::Linear)),
            log_linear: d.coefficients.is_none() && d.form == Some(DriverForm::LogLinear),
            refs: d.refs.clone().unwrap_or_default(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_parse_in_every_shape_the_runner_writes() {
        let want = NaiveDate::from_ymd_opt(2026, 11, 5)
            .unwrap()
            .and_hms_opt(0, 0, 0);
        for s in [
            "2026-11-05",
            "2026-11-05T00:00:00",
            "2026-11-05 00:00:00.000",
            "2026-11-05T00:00:00Z",
            "\"2026-11-05\"",
        ] {
            assert_eq!(parse_bucket(s), want, "{s}");
        }
        assert_eq!(parse_bucket("nope"), None);
    }

    #[test]
    fn date_range_is_inclusive_of_the_last_bucket() {
        let d = |n| {
            NaiveDate::from_ymd_opt(2026, 11, n)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        };
        assert_eq!(
            date_range(StepUnit::Day, (d(1), d(9))),
            json!(["2026-11-01", "2026-11-08"])
        );
        assert_eq!(
            date_range(StepUnit::Hour, (d(1), d(2))),
            json!(["2026-11-01T00:00:00", "2026-11-01T23:59:59"])
        );
    }
}
