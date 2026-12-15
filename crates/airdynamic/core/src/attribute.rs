//! Model wrong vs decision wrong (design §8.5).

use crate::error::{KResult, KernelError, check_len};
use oxy_airdynamic_wire::codes::Verdict;

/// One verdict per breach. `foresight_prob` is `π = 1 − F(threshold)` read at `t − L`.
/// `π < τ_f` is `ModelWrong`; foreseen and followed is `AcceptedRisk`; foreseen and not
/// followed (or no recommendation logged, `None`) is `DecisionWrong`. A `π` that is NaN or
/// outside `[0, 1]` is `InvalidRow`.
pub fn attribute(
    foresight_prob: &[f64],
    tau_f: f64,
    followed: &[Option<bool>],
) -> KResult<Vec<Verdict>> {
    if !(tau_f > 0.0 && tau_f < 1.0) {
        return Err(KernelError::Param("tau_f must be in (0, 1)"));
    }
    check_len("followed", foresight_prob.len(), followed.len())?;
    foresight_prob
        .iter()
        .zip(followed)
        .enumerate()
        .map(|(row, (&p, &f))| {
            if !(0.0..=1.0).contains(&p) {
                return Err(KernelError::InvalidRow {
                    row,
                    reason: "foresight probability outside [0, 1]",
                });
            }
            Ok(if p < tau_f {
                Verdict::ModelWrong
            } else if f == Some(true) {
                Verdict::AcceptedRisk
            } else {
                Verdict::DecisionWrong
            })
        })
        .collect()
}
