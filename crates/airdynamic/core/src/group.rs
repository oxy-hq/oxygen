//! Group residuals (spec §8.4): each member's z minus the group mean at the
//! same `t`, rescaled to unit variance under H0.

use crate::error::{KResult, KernelError, check_len};

/// Rows sorted by `(group, t)`; members of one group at one `t` are adjacent.
#[derive(Debug, Clone, Copy)]
pub struct GroupRows<'a> {
    pub group_idx: &'a [u32],
    pub t: &'a [i64],
    pub z: &'a [f64],
}

#[derive(Debug, Clone, PartialEq)]
pub struct GroupOut {
    /// `z̃` in input order.
    pub z_tilde: Vec<f64>,
    /// `(group, t, √n·z̄)` ordered by `(group, t)`.
    pub group_z: Vec<(u32, i64, f64)>,
}

fn check(rows: &GroupRows) -> KResult<()> {
    let n = rows.z.len();
    for (what, got) in [("group_idx", rows.group_idx.len()), ("t", rows.t.len())] {
        check_len(what, n, got)?;
    }
    for i in 0..n {
        if !rows.z[i].is_finite() {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "z not finite",
            });
        }
        if i > 0 && (rows.group_idx[i], rows.t[i]) < (rows.group_idx[i - 1], rows.t[i - 1]) {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "rows not sorted by (group, t)",
            });
        }
    }
    Ok(())
}

/// For each `(group, t)` with `n ≥ n_min` members: `z̃ = (z − z̄)·√(n/(n−1))`
/// and a `group_z` entry `√n·z̄`; with fewer, `z̃ = z` and no entry.
pub fn group_residual(rows: &GroupRows, n_min: usize) -> KResult<GroupOut> {
    if n_min < 2 {
        return Err(KernelError::Param("n_min must be at least 2"));
    }
    check(rows)?;
    let n = rows.z.len();
    let mut z_tilde = rows.z.to_vec();
    let mut group_z = Vec::new();
    let mut start = 0;
    while start < n {
        let key = (rows.group_idx[start], rows.t[start]);
        let mut end = start + 1;
        while end < n && (rows.group_idx[end], rows.t[end]) == key {
            end += 1;
        }
        let count = end - start;
        if count >= n_min {
            let c = count as f64;
            let mean = rows.z[start..end].iter().sum::<f64>() / c;
            let scale = (c / (c - 1.0)).sqrt();
            for i in start..end {
                z_tilde[i] = (rows.z[i] - mean) * scale;
            }
            group_z.push((key.0, key.1, c.sqrt() * mean));
        }
        start = end;
    }
    Ok(GroupOut { z_tilde, group_z })
}
