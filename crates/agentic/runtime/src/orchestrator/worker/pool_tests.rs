//! The process slot pools.

use super::*;

/// Request-initiated drives must not queue behind queue-claimed work.
#[test]
fn direct_drives_and_queue_work_have_separate_pools() {
    let queue = process_slots(SlotPool::Queue);
    let direct = process_slots(SlotPool::Direct);
    assert!(!Arc::ptr_eq(queue, direct));
    assert!(Arc::ptr_eq(queue, process_slots(SlotPool::Queue)));
    assert!(Arc::ptr_eq(direct, process_slots(SlotPool::Direct)));
}
