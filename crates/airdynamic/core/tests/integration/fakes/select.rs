//! Row copies between batches of one type, for the store's readers.

use oxy_airdynamic::batch::{DecisionBatch, ObservationBatch, PredictionBatch, StateBatch};

pub(super) fn push_obs(dst: &mut ObservationBatch, src: &ObservationBatch, i: usize) {
    dst.series.push(src.series[i].clone());
    dst.target.push(src.target[i].clone());
    dst.t.push(src.t[i]);
    dst.lo.push(src.lo[i]);
    dst.hi.push(src.hi[i]);
    dst.kind.push(src.kind[i]);
    dst.obs_version.push(src.obs_version[i]);
    dst.observed_at.push(src.observed_at[i]);
}

pub(super) fn push_state(dst: &mut StateBatch, src: &StateBatch, i: usize) {
    dst.series.push(src.series[i].clone());
    dst.t.push(src.t[i]);
    dst.feature.push(src.feature[i].clone());
    dst.value.push(src.value[i]);
    dst.available_at.push(src.available_at[i]);
}

pub(super) fn push_decision(dst: &mut DecisionBatch, src: &DecisionBatch, i: usize) {
    dst.series.push(src.series[i].clone());
    dst.t.push(src.t[i]);
    dst.action.push(src.action[i].clone());
    dst.recommended.push(src.recommended[i]);
    dst.taken.push(src.taken[i]);
    dst.propensity.push(src.propensity[i]);
    dst.arm.push(src.arm[i].clone());
    dst.policy_version.push(src.policy_version[i].clone());
    dst.recorded_at.push(src.recorded_at[i]);
    dst.first_seen.push(src.first_seen[i]);
    dst.mutated.push(src.mutated[i]);
}

/// Appends row `i` of `src` to `dst`, which must share `src`'s level grid.
pub(super) fn push_prediction(dst: &mut PredictionBatch, src: &PredictionBatch, i: usize) {
    let k = src.levels.len();
    dst.id.push(src.id[i]);
    dst.series.push(src.series[i].clone());
    dst.target.push(src.target[i].clone());
    dst.t.push(src.t[i]);
    dst.issued_at.push(src.issued_at[i]);
    dst.recorded_at.push(src.recorded_at[i]);
    dst.horizon.push(src.horizon[i]);
    dst.producer.push(src.producer[i].clone());
    dst.q.extend_from_slice(&src.q[i * k..(i + 1) * k]);
    dst.point.push(src.point[i]);
    dst.epistemic_sd.push(src.epistemic_sd[i]);
    dst.prob.push(src.prob[i]);
    dst.backfill.push(src.backfill[i]);
    dst.support_violation.push(src.support_violation[i]);
}
