//! Data-check row functions: backfill, leakage, settlement, decision mutation.
use crate::error::{IssueCode, KResult, KernelError, RowIssue, check_len, row_u32};
use oxy_airdynamic_wire::codes::CensorKind;

/// Timestamps (microseconds) that decide whether a record is a backfill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsOf {
    pub recorded_at_us: i64,
    pub issued_at_us: i64,
    pub target_start_utc_us: i64,
    pub grace_us: i64,
}

/// Per-row decision-history flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mutations {
    pub first_seen: Vec<bool>,
    pub mutated: Vec<bool>,
}

/// A record is a backfill when it was recorded after the target period began,
/// or lagged its issue time by more than the grace.
pub fn is_backfill(r: &AsOf) -> bool {
    r.recorded_at_us > r.target_start_utc_us
        || r.recorded_at_us.saturating_sub(r.issued_at_us) > r.grace_us
}

/// Rows whose `available_at` is later than the issue time (information leak).
pub fn leak_issues(available_at_us: &[i64], issued_at_us: &[i64]) -> KResult<Vec<RowIssue>> {
    check_len("issued_at_us", available_at_us.len(), issued_at_us.len())?;
    let mut out = Vec::new();
    for (i, (a, s)) in available_at_us.iter().zip(issued_at_us).enumerate() {
        if a > s {
            out.push(RowIssue {
                row: row_u32(i)?,
                code: IssueCode::Leak,
            });
        }
    }
    Ok(out)
}

/// Rows past the settled horizon that are not marked `Unsettled`.
pub fn settlement_issues(
    t: &[i64],
    kind: &[CensorKind],
    settled_through: i64,
) -> KResult<Vec<RowIssue>> {
    check_len("kind", t.len(), kind.len())?;
    let mut out = Vec::new();
    for (i, (&ti, &k)) in t.iter().zip(kind).enumerate() {
        if ti > settled_through && k != CensorKind::Unsettled {
            out.push(RowIssue {
                row: row_u32(i)?,
                code: IssueCode::AfterSettled,
            });
        }
    }
    Ok(out)
}

/// Flags each key's first row and every row of a key whose `taken` later changed.
/// Rows must be non-decreasing in `(key_idx, recorded_at_us)`; `taken` must not be NaN.
pub fn decision_mutations(
    key_idx: &[u32],
    recorded_at_us: &[i64],
    taken: &[f64],
) -> KResult<Mutations> {
    let n = key_idx.len();
    check_len("recorded_at_us", n, recorded_at_us.len())?;
    check_len("taken", n, taken.len())?;
    let mut first_seen = vec![false; n];
    let mut mutated = vec![false; n];
    let mut group_start = 0;
    for i in 0..n {
        if taken[i].is_nan() {
            return Err(KernelError::InvalidRow {
                row: i,
                reason: "taken is NaN",
            });
        }
        if i > 0 {
            let prev = (key_idx[i - 1], recorded_at_us[i - 1]);
            if (key_idx[i], recorded_at_us[i]) < prev {
                return Err(KernelError::InvalidRow {
                    row: i,
                    reason: "rows not sorted by (key, recorded_at)",
                });
            }
        }
        if i == 0 || key_idx[i] != key_idx[i - 1] {
            group_start = i;
            first_seen[i] = true;
        } else if taken[i] != taken[group_start] {
            mutated[group_start..=i].fill(true);
        }
        // Later rows of an already-mutated group inherit the flag.
        if i > group_start && mutated[group_start] {
            mutated[i] = true;
        }
    }
    Ok(Mutations {
        first_seen,
        mutated,
    })
}
