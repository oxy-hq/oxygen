//! The read routes' queries (`GET …/worlds`, `…/scores`, `…/coverage`, `…/checks`): the SQL
//! and the rows it parses to, so the handlers in `api::read` only parse, call and serialize.
//!
//! **Airhouse reads** go through [`AirhouseSql::query_routes`] only: as `Reader` on the
//! analytics pool, a table not created yet reading as no rows. A route never runs the DDL.
//! Each is one `SELECT` over the store's dedupe (design §10.2, `store/reads/sql.rs`):
//! committed runs only, one row per logical key per run, so a re-appended run counts once.
//!
//! **The defaults** (design §10.3): `world_kind = 'real'`, settled rows, `backfill = false`
//! unless asked. Each prediction's winning score is picked first, over every committed
//! version ([`SCORE_WINNER`]), and only then filtered: a prediction whose winner is `closed`
//! (a retraction) is dropped, with its levels, rather than falling back to an older score.
//! Levels are read from the winner's run only.

pub mod checks;
pub mod coverage;
pub mod scores;
pub mod worlds;

use crate::store::sql::{bool_lit, censor_name, str_lit};
use crate::store::{AirhouseSql, Keyed, SCORE_WINNER, Scope};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic_wire::codes::{CensorKind, WorldKind};
use serde::Deserialize;
use uuid::Uuid;

type Rows = Vec<Vec<Option<String>>>;

/// One workspace's Airhouse, as the read routes reach it.
pub struct RouteReader<'a> {
    pub sql: &'a dyn AirhouseSql,
    pub ws: Uuid,
}

impl RouteReader<'_> {
    async fn rows(&self, sql: &str) -> Result<Rows, PortError> {
        Ok(self.sql.query_routes(self.ws, sql).await?)
    }
}

/// The rows a read sees: the world's real runs, committed.
fn real(world: &str) -> Scope<'_> {
    Scope {
        world,
        kind: Some(WorldKind::Real),
    }
}

/// Which scores a `…/scores` or `…/coverage` read aggregates (its query string).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub target: Option<String>,
    pub producer: Option<String>,
    pub horizon: Option<u32>,
    /// Backfilled predictions instead of live ones.
    #[serde(default)]
    pub backfill: bool,
}

/// Each prediction's winning score in `world`, kept when it is settled, not a retraction, and
/// in `slice`: a subquery, to alias.
fn winners(world: &str, slice: &Slice) -> String {
    let ranked = Keyed {
        table: "scores",
        key: "prediction_id",
        filter: real(world).visible(),
    }
    .ranked(SCORE_WINNER);
    let mut keep = vec![
        "settled".to_string(),
        format!(
            "censor_kind <> {}",
            str_lit(censor_name(CensorKind::Closed))
        ),
        format!("backfill = {}", bool_lit(slice.backfill)),
    ];
    if let Some(t) = &slice.target {
        keep.push(format!("target = {}", str_lit(t)));
    }
    if let Some(p) = &slice.producer {
        keep.push(format!("producer = {}", str_lit(p)));
    }
    if let Some(h) = slice.horizon {
        keep.push(format!("horizon = {h}"));
    }
    format!("(SELECT * FROM {ranked} AS w WHERE {})", keep.join(" AND "))
}

/// A ratio, `None` when the denominator is zero or either side is missing or not finite.
fn ratio(num: Option<f64>, den: Option<f64>) -> Option<f64> {
    let v = num? / den.filter(|d| *d != 0.0)?;
    v.is_finite().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slice_filters_after_the_winner_is_picked() {
        let slice = Slice {
            target: Some("o'brien".into()),
            horizon: Some(7),
            ..Slice::default()
        };
        let sql = winners("toy", &slice);
        let rank = sql.find("rank_ = 1").expect("ranked");
        let closed = sql
            .find("censor_kind <> 'closed'")
            .expect("drops retractions");
        assert!(rank < closed, "{sql}");
        assert!(sql.contains("target = 'o''brien'"), "{sql}");
        assert!(sql.contains("horizon = 7") && sql.contains("backfill = FALSE"));
        assert!(sql.contains("world_kind = 'real'"), "{sql}");
    }

    #[test]
    fn a_ratio_over_nothing_is_none() {
        assert_eq!(ratio(Some(1.0), Some(0.0)), None);
        assert_eq!(ratio(None, Some(2.0)), None);
        assert_eq!(ratio(Some(1.0), Some(4.0)), Some(0.25));
    }
}
