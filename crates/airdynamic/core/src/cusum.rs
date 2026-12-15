//! Two-sided CUSUM on PIT z-scores (spec §8.4), the Siegmund threshold and
//! the empirically calibrated threshold.

use crate::error::{KResult, KernelError, check_len};
use oxy_airdynamic_wire::codes::{Dir, HitKind};
use oxy_airdynamic_wire::hash::splitmix64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CusumParams {
    pub k: f64,
    pub h: f64,
    pub close_after: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CusumState {
    pub s_pos: f64,
    pub s_neg: f64,
    pub quiet: u32,
    pub open_up: bool,
    pub open_down: bool,
    pub last_t: i64,
}

impl Default for CusumState {
    fn default() -> Self {
        Self {
            s_pos: 0.0,
            s_neg: 0.0,
            quiet: 0,
            open_up: false,
            open_down: false,
            last_t: i64::MIN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub key_idx: u32,
    pub t: i64,
    pub dir: Dir,
    pub kind: HitKind,
    pub stat: f64,
}

/// Rows a per-key detector kernel folds (`cusum`, `lag1_update`), grouped by key.
#[derive(Debug, Clone, Copy)]
pub struct DetectorRows<'a> {
    pub key_idx: &'a [u32],
    pub t: &'a [i64],
    pub z: &'a [f64],
}

/// Batch validation shared by every per-key kernel over `DetectorRows`: shapes,
/// key range, finite z, keys grouped, and `t` strictly increasing against the
/// key's `last_t(key)` and within the call.
pub(crate) fn validate(
    rows: &DetectorRows,
    n_keys: usize,
    last_t: impl Fn(usize) -> i64,
) -> KResult<()> {
    let n = rows.z.len();
    for (what, got) in [("key_idx", rows.key_idx.len()), ("t", rows.t.len())] {
        check_len(what, n, got)?;
    }
    let mut finished = vec![false; n_keys];
    let mut cur: Option<(u32, i64)> = None;
    for i in 0..n {
        let key = rows.key_idx[i];
        if key as usize >= n_keys {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "key_idx out of range",
            });
        }
        if !rows.z[i].is_finite() {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "z not finite",
            });
        }
        let prev_t = match cur {
            Some((k, t)) if k == key => t,
            Some((k, _)) => {
                finished[k as usize] = true;
                if finished[key as usize] {
                    return Err(KernelError::InvalidRow {
                        row: i,
                        reason: "rows not grouped by key",
                    });
                }
                last_t(key as usize)
            }
            None => last_t(key as usize),
        };
        if rows.t[i] <= prev_t {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "t not strictly increasing",
            });
        }
        cur = Some((key, rows.t[i]));
    }
    Ok(())
}

struct Row {
    key_idx: u32,
    t: i64,
    z: f64,
}

fn step(p: &CusumParams, st: &mut CusumState, row: Row, out: &mut Vec<Hit>) {
    let Row { key_idx, t, z } = row;
    st.last_t = t;
    st.s_pos = (st.s_pos + z - p.k).max(0.0);
    st.s_neg = (st.s_neg - z - p.k).max(0.0);
    let mut active = false;
    if st.s_pos > p.h {
        active = true;
        if !st.open_up {
            st.open_up = true;
            out.push(Hit {
                key_idx,
                t,
                dir: Dir::Up,
                kind: HitKind::Open,
                stat: st.s_pos,
            });
        }
        st.s_pos = 0.0;
    }
    if st.s_neg > p.h {
        active = true;
        if !st.open_down {
            st.open_down = true;
            out.push(Hit {
                key_idx,
                t,
                dir: Dir::Down,
                kind: HitKind::Open,
                stat: st.s_neg,
            });
        }
        st.s_neg = 0.0;
    }
    if !(st.open_up || st.open_down) {
        st.quiet = 0;
        return;
    }
    if active || st.s_pos != 0.0 || st.s_neg != 0.0 {
        st.quiet = 0;
        return;
    }
    st.quiet += 1;
    if st.quiet >= p.close_after {
        close_open_sides(st, key_idx, t, out);
    }
}

fn close_open_sides(st: &mut CusumState, key_idx: u32, t: i64, out: &mut Vec<Hit>) {
    for (open, dir) in [(&mut st.open_up, Dir::Up), (&mut st.open_down, Dir::Down)] {
        if *open {
            *open = false;
            out.push(Hit {
                key_idx,
                t,
                dir,
                kind: HitKind::Close,
                stat: 0.0,
            });
        }
    }
    st.quiet = 0;
}

/// Run the two-sided CUSUM over rows grouped by key. The params (`k` finite and ≥ 0, `h`
/// finite and > 0, else `Param`) and the whole batch are validated first; on error no state
/// changes.
pub fn cusum(p: &CusumParams, states: &mut [CusumState], rows: &DetectorRows) -> KResult<Vec<Hit>> {
    if !(p.k.is_finite() && p.k >= 0.0) {
        return Err(KernelError::Param("k must be finite and >= 0"));
    }
    if !(p.h.is_finite() && p.h > 0.0) {
        return Err(KernelError::Param("h must be finite and > 0"));
    }
    validate(rows, states.len(), |k| states[k].last_t)?;
    let mut out = Vec::new();
    for i in 0..rows.z.len() {
        let key = rows.key_idx[i];
        let row = Row {
            key_idx: key,
            t: rows.t[i],
            z: rows.z[i],
        };
        step(p, &mut states[key as usize], row, &mut out);
    }
    Ok(out)
}

/// Siegmund's ARL0 approximation threshold, solved by bisection. `arl0` must lie in
/// `(1, 100_000]`.
pub fn cusum_h_for_arl0(k: f64, arl0: f64) -> KResult<f64> {
    if !(k.is_finite() && k > 0.0) {
        return Err(KernelError::Param("k must be positive"));
    }
    check_arl0(arl0)?;
    let f = |h: f64| {
        let kb = 2.0 * k * (h + 1.166);
        (kb.exp() - kb - 1.0) / (2.0 * k * k)
    };
    let (mut lo, mut hi) = (0.0_f64, 30.0_f64);
    if arl0 < f(lo) || arl0 > f(hi) {
        return Err(KernelError::Param("arl0 outside the solvable range"));
    }
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < arl0 {
            lo = mid;
        } else {
            hi = mid;
        }
        if hi - lo < 1e-12 {
            break;
        }
    }
    Ok(0.5 * (lo + hi))
}

#[derive(Debug, Clone, Copy)]
pub struct Calibrate<'a> {
    pub z_sample: &'a [f64],
    pub k: f64,
    pub arl0: f64,
    pub seed: u64,
}

const CAL_RUNS: u64 = 400;
const CAL_ITERS: u32 = 30;
const CAL_H_LO: f64 = 0.5;
const CAL_H_HI: f64 = 20.0;
/// The largest ARL0 a kernel accepts (the world file's `arl0_steps` bound too).
const MAX_ARL0: f64 = 100_000.0;

fn check_arl0(arl0: f64) -> KResult<()> {
    if !(arl0.is_finite() && arl0 > 1.0) {
        return Err(KernelError::Param("arl0 must exceed 1"));
    }
    if arl0 > MAX_ARL0 {
        return Err(KernelError::Param("arl0 must be at most 100,000"));
    }
    Ok(())
}

fn mean_run_length(centred: &[f64], k: f64, h: f64, cap: u64, seed: u64) -> f64 {
    let n = centred.len() as u64;
    let mut total = 0.0;
    for r in 0..CAL_RUNS {
        let mut s = 0.0_f64;
        let mut len = cap;
        for i in 0..cap {
            let idx = (splitmix64(seed ^ (r << 32) ^ i) % n) as usize;
            s = (s + centred[idx] - k).max(0.0);
            if s > h {
                len = i + 1;
                break;
            }
        }
        total += len as f64;
    }
    total / CAL_RUNS as f64
}

fn check_calibrate(c: &Calibrate) -> KResult<()> {
    if c.z_sample.len() < 200 {
        return Err(KernelError::Param("z_sample needs ≥ 200 points"));
    }
    if c.z_sample.iter().any(|v| !v.is_finite()) {
        return Err(KernelError::Param("z_sample must be finite"));
    }
    if !(c.k.is_finite() && c.k > 0.0) {
        return Err(KernelError::Param("k must be positive"));
    }
    check_arl0(c.arl0)
}

/// The `h` at which CUSUM over seeded iid draws from the centred sample meets the declared
/// ARL0 on both sides: the bisection runs on the worse of the upward side and the downward
/// side (the upward run over the negated centred sample), so a skewed sample cannot alarm
/// early on its heavy side. `Param` if `arl0` is above 100,000, or if the bisection
/// saturates at either end of `[0.5, 20]` (the answer lies outside it).
pub fn cusum_h_calibrate(c: &Calibrate) -> KResult<f64> {
    check_calibrate(c)?;
    let mean = c.z_sample.iter().sum::<f64>() / c.z_sample.len() as f64;
    let up: Vec<f64> = c.z_sample.iter().map(|v| v - mean).collect();
    let down: Vec<f64> = up.iter().map(|v| -v).collect();
    let cap = (20.0 * c.arl0).ceil() as u64;
    let worst = |h: f64| {
        let a = mean_run_length(&up, c.k, h, cap, c.seed);
        if a < c.arl0 {
            a
        } else {
            a.min(mean_run_length(&down, c.k, h, cap, c.seed))
        }
    };
    let (mut lo, mut hi) = (CAL_H_LO, CAL_H_HI);
    for _ in 0..CAL_ITERS {
        let mid = 0.5 * (lo + hi);
        if worst(mid) < c.arl0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if lo == CAL_H_LO || hi == CAL_H_HI {
        return Err(KernelError::Param(
            "calibrated h saturates the search range [0.5, 20]",
        ));
    }
    Ok(0.5 * (lo + hi))
}
