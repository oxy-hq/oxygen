//! `scores` and `score_levels` rows.
//!
//! `ScoreBatch.cover` adds no column: its cells are the `coverage` rows of `score_levels`
//! (credit as `value`, state as `cover_state`), and a row without a distribution holds only
//! placeholders there. A `closed` row is a retraction: `informative` and every metric are
//! written `NULL` (design §10.2), though the batch holds placeholders there.

use super::{Run, Table, inserts, model_cells};
use crate::store::sql::{
    bool_lit, censor_name, cover_name, f64_lit, hex_lit, opt_f64_lit, opt_str_lit, str_lit, ts_lit,
};
use oxy_airdynamic::batch::ScoreBatch;
use oxy_airdynamic::rows::ScoreLevels;
use oxy_airdynamic_wire::codes::CensorKind;

const SCORES: Table = Table {
    name: "scores",
    cols: "revision_id, module_build_id, kernel_version, scored_at, prediction_id, \
           obs_version, obs_observed_at, pred_recorded_at, series_key, group_key, target, \
           model_id, producer, model_version, config_hash, horizon, issued_at, backfill, \
           settled, t, target_time, censor_kind, support_violation, has_dist, informative, \
           zero_mass, residual, pit_z, log_score, pit_u, point, value_weight, y_ref",
};
const SCORE_LEVELS: Table = Table {
    name: "score_levels",
    cols: "prediction_id, obs_observed_at, metric, level, value, cover_state, scored_at",
};

pub(super) fn statements(r: &Run<'_>, s: &ScoreBatch, l: &ScoreLevels) -> Vec<String> {
    let stamp = [
        str_lit(&s.stamp.revision),
        str_lit(&s.stamp.module_build),
        str_lit(&s.stamp.kernel),
        r.at(),
    ];
    let rows: Vec<String> = (0..s.len())
        .map(|i| {
            let mut cells = stamp.to_vec();
            cells.extend(head(r, s, i));
            cells.extend(metrics(s, i));
            r.tuple(&cells)
        })
        .collect();
    let mut out = inserts(&SCORES, &rows);
    out.extend(inserts(&SCORE_LEVELS, &levels(r, l)));
    out
}

/// What was scored: the prediction, the observation version and the row's keys.
fn head(r: &Run<'_>, s: &ScoreBatch, i: usize) -> Vec<String> {
    let [model_id, producer, version, config] = model_cells(&s.producer[i]);
    vec![
        hex_lit(&s.prediction[i]),
        hex_lit(&s.obs_version[i]),
        ts_lit(s.obs_observed_at[i]),
        ts_lit(s.pred_recorded_at[i]),
        str_lit(&s.series[i].0),
        opt_str_lit(s.group[i].as_deref()),
        str_lit(&s.target[i].0),
        model_id,
        producer,
        version,
        config,
        s.horizon[i].to_string(),
        ts_lit(s.issued_at[i]),
        bool_lit(s.backfill[i]).to_string(),
        bool_lit(s.settled[i]).to_string(),
        s.t[i].to_string(),
        r.target_time(s.t[i]),
        str_lit(censor_name(s.kind[i])),
        s.support_violation[i].to_string(),
    ]
}

/// The row's flags and metrics, `has_dist` through `y_ref`. On a retraction (`closed`, design
/// §10.2) `informative` and every metric are `NULL`; `has_dist` and `zero_mass` are kept. A
/// zero-mass row's `-inf` log score writes `NULL`.
fn metrics(s: &ScoreBatch, i: usize) -> Vec<String> {
    let mut cells = vec![
        bool_lit(s.has_dist[i]).to_string(),
        bool_lit(s.informative[i]).to_string(),
        bool_lit(s.zero_mass[i]).to_string(),
    ];
    if s.kind[i] == CensorKind::Closed {
        cells[1] = "NULL".to_string();
        cells.extend(std::iter::repeat_n("NULL".to_string(), 7));
        return cells;
    }
    cells.extend([
        f64_lit(s.residual[i]),
        opt_f64_lit(s.z[i]),
        opt_f64_lit(s.log_score[i]),
        opt_f64_lit(s.pit_u[i]),
        f64_lit(s.point[i]),
        opt_f64_lit(s.value_weight[i]),
        f64_lit(s.y_ref[i]),
    ]);
    cells
}

fn levels(r: &Run<'_>, l: &ScoreLevels) -> Vec<String> {
    (0..l.len())
        .map(|i| {
            r.tuple(&[
                hex_lit(&l.prediction[i]),
                ts_lit(l.obs_observed_at[i]),
                str_lit(l.metric[i].as_str()),
                f64_lit(l.level[i]),
                f64_lit(l.value[i]),
                opt_str_lit(l.state[i].map(cover_name)),
                r.at(),
            ])
        })
        .collect()
}
