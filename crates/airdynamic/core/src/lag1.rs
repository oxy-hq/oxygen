//! Lag-1 residual autocorrelation with mergeable state, and
//! Benjamini–Hochberg FDR control (spec §8.4).

use crate::cusum::{DetectorRows, validate};
use crate::error::{KResult, KernelError};
use crate::normal::norm_cdf;

/// Per-key pair sums. `last_t == i64::MIN` means no row seen yet.
#[derive(Clone, PartialEq, Debug)]
pub struct Lag1State {
    pub m: u64,
    pub sxy: f64,
    pub sxx: f64,
    pub syy: f64,
    pub last_t: i64,
    pub last_z: f64,
}

impl Default for Lag1State {
    fn default() -> Self {
        Self {
            m: 0,
            sxy: 0.0,
            sxx: 0.0,
            syy: 0.0,
            last_t: i64::MIN,
            last_z: 0.0,
        }
    }
}

/// Fold rows grouped by key into the states. A pair counts when
/// `t == last_t + step`; a row that makes no pair still becomes the new last.
/// `step` must be positive (`Param`). The whole batch is validated first (as `cusum`); on
/// error no state changes.
pub fn lag1_update(s: &mut [Lag1State], rows: &DetectorRows, step: i64) -> KResult<()> {
    if step <= 0 {
        return Err(KernelError::Param("step must be positive"));
    }
    validate(rows, s.len(), |k| s[k].last_t)?;
    for i in 0..rows.z.len() {
        let st = &mut s[rows.key_idx[i] as usize];
        let (t, z) = (rows.t[i], rows.z[i]);
        let paired = st.last_t != i64::MIN && st.last_t.checked_add(step) == Some(t);
        if paired {
            st.m += 1;
            st.sxy += st.last_z * z;
            st.sxx += st.last_z * st.last_z;
            st.syy += z * z;
        }
        st.last_t = t;
        st.last_z = z;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lag1Test {
    pub rho: f64,
    pub stat: f64,
    pub p: f64,
}

/// `ρ̂ = Sxy/√(Sxx·Syy)`, `T = √m·ρ̂`, `p = 2(1 − Φ(|T|))`. No pairs or zero
/// variance gives the null `(0, 0, 1)`.
pub fn lag1_test(s: &[Lag1State]) -> Vec<Lag1Test> {
    s.iter()
        .map(|st| {
            let denom = (st.sxx * st.syy).sqrt();
            if st.m == 0 || !(denom.is_finite() && denom > 0.0) {
                return Lag1Test {
                    rho: 0.0,
                    stat: 0.0,
                    p: 1.0,
                };
            }
            let rho = (st.sxy / denom).clamp(-1.0, 1.0);
            let stat = (st.m as f64).sqrt() * rho;
            Lag1Test {
                rho,
                stat,
                p: 2.0 * norm_cdf(-stat.abs()),
            }
        })
        .collect()
}

/// Step-up FDR control at level `q`. A NaN p-value counts in `m` and is never
/// rejected; `q` outside `(0, 1]` rejects nothing. Ties are ranked
/// by position, so equal p-values share one cutoff.
pub fn benjamini_hochberg(p: &[f64], q: f64) -> Vec<bool> {
    let mut out = vec![false; p.len()];
    if !(q > 0.0 && q <= 1.0) {
        return out;
    }
    let mut idx: Vec<usize> = (0..p.len()).filter(|&i| !p[i].is_nan()).collect();
    idx.sort_by(|&a, &b| p[a].total_cmp(&p[b]));
    let m = p.len() as f64;
    let cut = idx
        .iter()
        .enumerate()
        .rev()
        .find(|&(r, &i)| p[i] <= q * (r + 1) as f64 / m)
        .map(|(r, _)| r + 1);
    for &i in &idx[..cut.unwrap_or(0)] {
        out[i] = true;
    }
    out
}
