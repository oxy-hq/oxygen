//! The SQL every read is built from (design §10.2's dedupe), as text for one `simple_query`.
//!
//! A read keeps committed runs only (`run_id IN (SELECT run_id FROM …run_commits)`, which
//! tolerates a repeated marker), collapses one run's repeated rows per logical key
//! (`row_number() OVER (PARTITION BY <key>, run_id)`, which makes a re-append harmless), and
//! then, for a newest read, ranks the versions of each key newest first by its version
//! column, the run's `written_at`, then `run_id`. Every final `ORDER BY` ends in the key.

use crate::store::sql::str_lit;
use oxy_airdynamic_wire::codes::WorldKind;

/// Which rows a read may see: one world, and one world kind unless the read spans both.
pub(crate) struct Scope<'a> {
    pub world: &'a str,
    pub kind: Option<WorldKind>,
}

impl Scope<'_> {
    /// The world (and kind) filter, plus the committed-runs filter.
    pub fn visible(&self) -> String {
        let world = str_lit(self.world);
        let kind = self
            .kind
            .map(|k| format!(" AND world_kind = {}", str_lit(k.as_str())))
            .unwrap_or_default();
        format!(
            "world = {world}{kind} AND run_id IN \
             (SELECT run_id FROM oxy_airdynamic.run_commits WHERE world = {world})"
        )
    }
}

/// One logical key's rows of a table: `key` names its columns, `filter` keeps rows.
pub(crate) struct Keyed<'a> {
    pub table: &'a str,
    pub key: &'a str,
    pub filter: String,
}

impl Keyed<'_> {
    /// The committed rows `filter` keeps, one per key per run.
    pub fn deduped(&self) -> String {
        format!(
            "(SELECT * FROM (SELECT *, row_number() OVER (PARTITION BY {key}, run_id) AS dup_ \
             FROM oxy_airdynamic.{table} WHERE {filter}) AS r WHERE dup_ = 1)",
            key = self.key,
            table = self.table,
            filter = self.filter,
        )
    }

    /// [`Keyed::deduped`], then one row per key: the first by `order` (a newest read orders
    /// `<version> DESC, written_at DESC, run_id DESC`).
    pub fn ranked(&self, order: &str) -> String {
        format!(
            "(SELECT * FROM (SELECT *, row_number() OVER (PARTITION BY {key} ORDER BY {order}) \
             AS rank_ FROM {rows} AS d) AS n WHERE rank_ = 1)",
            key = self.key,
            rows = self.deduped(),
        )
    }
}

/// The order that picks a prediction's winning score among its committed versions: the
/// newest observation version, then the newest score, then `run_id`. A retraction (`closed`)
/// can win; the store's `scored` read and the read routes agree on the winner through this.
///
/// `scored_at` sits in the plan's `written_at` tiebreak slot: a score row's `scored_at` is its
/// run's write time (`RunRef::written_at_us`, the same instant `written_at` holds), stored as a
/// `TIMESTAMPTZ`, and a score run's write time is strictly increasing per world (the ledger's
/// stamp), so the later scoring of the same observation version wins.
pub(crate) const SCORE_WINNER: &str = "obs_observed_at DESC, scored_at DESC, run_id DESC";

/// `col` as text.
pub(crate) fn txt(col: &str) -> String {
    format!("CAST({col} AS VARCHAR)")
}

/// A `TIMESTAMPTZ` column as its UTC microseconds, as text.
pub(crate) fn us(col: &str) -> String {
    format!("CAST(epoch_us({col}) AS VARCHAR)")
}

/// `col BETWEEN lo AND hi`, an inverted range matching nothing.
pub(crate) fn between(col: &str, lo: i64, hi: i64) -> String {
    format!("{col} BETWEEN {lo} AND {hi}")
}

/// `col IN (…)` over quoted strings; never called with none.
pub(crate) fn in_list<'a>(col: &str, items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.into_iter().map(str_lit).collect();
    format!("{col} IN ({})", items.join(", "))
}
