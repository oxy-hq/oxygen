//! Batches sized by bytes, not rows: a run's process has a memory limit, so its batches
//! are as many rows as fit the budget the worker gives it, by what a row costs.

use super::super::caps::{self, Caps, ServerCaps, effective, rows_for_memory, sized_to_memory};
use super::super::payload::RequestBudgets;

const MIB: u64 = 1024 * 1024;

/// 512 MiB over (2.5 KiB the engine holds a row + 32 B × 56 steps × 6 sink columns).
#[test]
fn decision_rows_for_memory_divide_the_budget_by_a_rows_cost() {
    assert_eq!(
        rows_for_memory(512 * MIB, 56, 6),
        (512 * MIB / (2560 + 32 * 56 * 6)) as usize
    );
    // No `measure:` metrics: only the engine's share.
    assert_eq!(
        rows_for_memory(512 * MIB, 56, 0),
        (512 * MIB / 2560) as usize
    );
    // A budget smaller than one row still runs a row at a time.
    assert_eq!(rows_for_memory(10, 56, 6), 1);
}

fn server_caps() -> Caps {
    effective(ServerCaps::default(), None, RequestBudgets::default())
}

#[test]
fn decision_a_memory_budget_lowers_the_batch_never_raises_it() {
    let c = server_caps();
    assert_eq!(c.max_rows_per_batch, 1_000_000);
    let small = sized_to_memory(c, Some(64 * MIB), 56, 6);
    assert_eq!(small.max_rows_per_batch, rows_for_memory(64 * MIB, 56, 6));
    assert!(small.max_rows_per_batch < 1_000_000);
    let huge = sized_to_memory(c, Some(1 << 50), 56, 6);
    assert_eq!(
        huge.max_rows_per_batch, 1_000_000,
        "the server's cap still holds"
    );
    assert_eq!(sized_to_memory(c, None, 56, 6), c, "no budget: as before");
    let _ = caps::Caps { ..c };
}
