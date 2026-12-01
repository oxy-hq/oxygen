//! The budget's rules, and a connection opened with them.

use super::*;

const GIB: u64 = 1024 * MIB;

#[test]
fn a_cgroup_limit_is_a_number_or_unlimited() {
    assert_eq!(parse_cgroup_limit("2147483648\n"), Some(2 * GIB));
    assert_eq!(parse_cgroup_limit("max\n"), None, "cgroup v2's no limit");
    assert_eq!(
        parse_cgroup_limit("9223372036854771712"),
        None,
        "cgroup v1's no limit is a huge sentinel"
    );
    assert_eq!(parse_cgroup_limit(""), None);
    assert_eq!(parse_cgroup_limit("0"), None);
}

#[test]
fn meminfo_gives_the_machines_memory() {
    let meminfo = "MemTotal:       16384000 kB\nMemFree:  1 kB\n";
    assert_eq!(parse_meminfo_total(meminfo), Some(16_384_000 * 1024));
    assert_eq!(parse_meminfo_total("MemFree: 1 kB\n"), None);
}

/// Half the container for DuckDB, split four ways: 256 MiB of a 2 GiB pod,
/// where one instance alone took ~1.6 GiB.
#[test]
fn a_long_lived_instance_gets_an_eighth_with_a_floor() {
    assert_eq!(
        budget_bytes(None, Some(2 * GIB)),
        Some(2 * GIB / 1000 * 125)
    );
    assert_eq!(
        budget_bytes(None, Some(16 * GIB)),
        Some(16 * GIB / 1000 * 125)
    );
    // A small pod still gets the floor.
    assert_eq!(
        budget_bytes(None, Some(512 * MIB)),
        Some(LONG_LIVED_FLOOR_BYTES)
    );
    // Nothing known: DuckDB's own default.
    assert_eq!(budget_bytes(None, None), None);
}

#[test]
fn a_transient_instance_gets_a_tenth_capped_with_a_floor() {
    assert_eq!(
        transient_budget_bytes(None, Some(2 * GIB)),
        Some(2 * GIB / 100 * 10)
    );
    // 10% of 16 GiB is past the cap.
    assert_eq!(
        transient_budget_bytes(None, Some(16 * GIB)),
        Some(TRANSIENT_CAP_BYTES)
    );
    // 10% of 256 MiB is under the floor.
    assert_eq!(
        transient_budget_bytes(None, Some(256 * MIB)),
        Some(TRANSIENT_FLOOR_BYTES)
    );
    assert_eq!(transient_budget_bytes(None, None), None);
}

#[test]
fn a_set_budget_is_taken_as_given_per_instance() {
    assert_eq!(budget_bytes(Some(1024), Some(2 * GIB)), Some(GIB));
    assert_eq!(
        budget_bytes(Some(64), None),
        Some(64 * MIB),
        "under the floor, as set"
    );
    assert_eq!(
        transient_budget_bytes(Some(512), Some(2 * GIB)),
        Some(512 * MIB)
    );
    // Zero: as if unset.
    assert_eq!(
        budget_bytes(Some(0), Some(2 * GIB)),
        Some(2 * GIB / 1000 * 125)
    );
    assert_eq!(transient_budget_bytes(Some(0), None), None);
}

#[test]
fn threads_are_the_cores_at_most_four_unless_set() {
    assert_eq!(thread_count(None, 16), DEFAULT_MAX_THREADS);
    assert_eq!(thread_count(None, 2), 2);
    assert_eq!(thread_count(None, 0), 1);
    assert_eq!(thread_count(Some(8), 2), 8);
    assert_eq!(thread_count(Some(0), 16), DEFAULT_MAX_THREADS);
}

/// `current_setting(name)` of `conn`, as text.
fn setting(conn: &Connection, name: &str) -> String {
    conn.query_row(
        &format!("SELECT current_setting('{name}')::VARCHAR"),
        [],
        |row| row.get(0),
    )
    .expect(name)
}

/// A connection opened with the limits reports them back, each class its
/// own `memory_limit`.
#[test]
fn an_opened_connection_reports_its_limits() {
    let dir = std::env::temp_dir().join(format!("oxy-duckdb-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a spill directory");
    let limits = Limits {
        memory_limit_bytes: Some(300 * MIB),
        transient_memory_limit_bytes: Some(100 * MIB),
        threads: 2,
        temp_directory: Some(dir.clone()),
    };
    let open = |instance| {
        Connection::open_in_memory_with_flags(config_for(&limits, instance).expect("a config"))
            .expect("open")
    };
    let long_lived = open(Instance::LongLived);
    let memory = setting(&long_lived, "memory_limit");
    assert!(
        memory.contains("300") || memory.contains("314"),
        "memory_limit is DuckDB's rendering of 300 MiB: {memory}"
    );
    assert_eq!(setting(&long_lived, "threads"), "2");
    assert_eq!(
        setting(&long_lived, "temp_directory"),
        dir.to_string_lossy()
    );
    let transient = setting(&open(Instance::Transient), "memory_limit");
    assert!(
        transient.contains("100") || transient.contains("104"),
        "memory_limit is DuckDB's rendering of 100 MiB: {transient}"
    );
}

/// The process's connections open, bounded.
#[test]
fn the_process_connections_open_bounded() {
    for conn in [
        open_in_memory().expect("open"),
        open_in_memory_transient().expect("open"),
    ] {
        assert_eq!(setting(&conn, "threads"), limits().threads.to_string());
    }
}
