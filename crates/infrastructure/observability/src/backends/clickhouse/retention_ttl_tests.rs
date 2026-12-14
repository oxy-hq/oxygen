use super::retention_ttl_sql;

/// Regression guard for the retention feature never having worked. Every
/// timestamp column on these tables is `DateTime64`, which ClickHouse
/// refuses as a TTL expression (`Code: 450 BAD_TTL_EXPRESSION`). The ALTER
/// therefore failed on the first table and returned early, so no
/// observability table ever received a TTL.
///
/// Observed in oxy-dev on 2026-09-03: `observability_spans` held 54 days
/// and 12.9M rows with no TTL clause at all, and its 510 MiB parts could no
/// longer be merged inside the server's 3.2 GiB memory cap.
#[test]
fn casts_datetime64_columns_to_datetime() {
    let sql = retention_ttl_sql("observability_spans", "timestamp", 90);
    assert!(
        sql.contains("toDateTime(timestamp)"),
        "TTL column must be cast out of DateTime64, got: {sql}"
    );
    assert!(
        !sql.contains("TTL timestamp +"),
        "bare DateTime64 column is rejected by ClickHouse: {sql}"
    );
}

/// The interval and DELETE action must survive the cast.
#[test]
fn keeps_interval_and_delete_action() {
    assert_eq!(
        retention_ttl_sql("observability_metric_usage", "created_at", 30),
        "ALTER TABLE observability_metric_usage MODIFY TTL toDateTime(created_at) + INTERVAL 30 DAY DELETE"
    );
}

/// `ttl_only_drop_parts` is only sound on a partitioned table: it removes a
/// part only once EVERY row in it has expired, and on an unpartitioned
/// table merges keep folding fresh rows into the same part, so that never
/// happens and the TTL silently deletes nothing.
///
/// This pins the third field of `RETENTION_TABLES` to the actual DDL rather
/// than to a comment, so adding `PARTITION BY` to a table — or adding a new
/// unpartitioned one to the list — fails here instead of silently
/// disabling its retention in production.
#[test]
fn partition_flag_matches_the_schema_ddl() {
    for (table, _, partitioned, _) in super::RETENTION_TABLES {
        let ddl = crate::backends::clickhouse::schema::ALL_DDL
            .iter()
            .find(|d| d.contains(&format!("CREATE TABLE IF NOT EXISTS {table} (")))
            .unwrap_or_else(|| panic!("no DDL in ALL_DDL for {table}"));
        assert_eq!(
            ddl.contains("PARTITION BY"),
            *partitioned,
            "{table}: RETENTION_TABLES says partitioned={partitioned}, DDL disagrees"
        );
    }
}

/// Zero means "no retention": remove the TTL rather than setting a
/// zero-day one, which would delete everything on the next merge.
#[test]
fn zero_days_removes_ttl_rather_than_expiring_everything() {
    let sql = retention_ttl_sql("observability_spans", "timestamp", 0);
    assert_eq!(sql, "ALTER TABLE observability_spans REMOVE TTL");
    assert!(!sql.contains("INTERVAL 0 DAY"), "must not set a 0-day TTL");
}
