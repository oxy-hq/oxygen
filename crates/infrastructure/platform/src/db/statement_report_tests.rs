use chrono::TimeZone;

use super::*;

fn stat(query: &str, calls: i64, total_ms: f64, rows: i64) -> StatementStat {
    StatementStat::new(
        (query, None),
        calls,
        total_ms,
        total_ms / calls as f64,
        rows,
    )
}

#[test]
fn the_budget_is_a_mean_over_one_hundred_milliseconds() {
    assert!(
        !stat("SELECT 1", 10, 1000.0, 10).over_budget(),
        "100 ms is within"
    );
    assert!(stat("SELECT 1", 10, 1001.0, 10).over_budget());
    assert_eq!(REQUEST_PATH_BUDGET_MS, 100.0);
}

#[test]
fn over_budget_counts_each_statement_once_across_both_lists() {
    let slow = stat("SELECT slow", 20, 10_000.0, 20);
    let fast = stat("SELECT fast", 1000, 5_000.0, 1000);
    let other_slow = stat("SELECT other", 10, 2_000.0, 10);
    let report = StatementReport {
        since: None,
        by_total: vec![slow.clone(), fast.clone()],
        by_mean: vec![slow, other_slow, fast],
    };
    assert_eq!(report.over_budget_count(), 2);
}

#[test]
fn the_message_names_the_window_the_budget_and_every_statement() {
    let report = StatementReport {
        since: Some(Utc.with_ymd_and_hms(2026, 11, 2, 4, 5, 0).unwrap()),
        by_total: vec![
            stat(
                "SELECT * FROM agentic_task_queue WHERE id = $1",
                1_234_567,
                2_469_134.0,
                1_234_567,
            ),
            stat("SELECT `quoted` FROM t", 4, 1_000.0, 40),
        ],
        by_mean: vec![],
    };
    let text = render(&report);
    assert!(
        text.contains("counted since 2026-11-02 04:05 UTC"),
        "{text}"
    );
    assert!(text.contains("Request-path budget: 100 ms mean"), "{text}");
    assert!(text.contains("Over it here: 1."), "{text}");
    assert!(
        text.contains(
            "1. total 2,469,134 ms · 1,234,567 calls · mean 2.0 ms · 1.0 rows/call\n    \
             `SELECT * FROM agentic_task_queue WHERE id = $1`"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "2. total 1,000 ms · 4 calls · mean 250.0 ms · 10.0 rows/call · *over budget*"
        ),
        "{text}"
    );
    assert!(
        text.contains("`SELECT 'quoted' FROM t`"),
        "a backtick ends no code span: {text}"
    );
    assert!(
        text.contains("*By mean time (at least 10 calls)*\nNothing recorded."),
        "{text}"
    );
    assert!(text.contains("\"Query-time budget\""), "{text}");

    let unknown = render(&StatementReport {
        since: None,
        ..report
    });
    assert!(unknown.contains("did not say when"), "{unknown}");
}

/// Slack reads `<…>` as a link or a mention and `&` as an entity, so a
/// predicate, a redacted statement and the view's own `<insufficient
/// privilege>` row must arrive escaped, inside their code span.
#[test]
fn the_message_escapes_what_slack_would_read_as_markup() {
    let report = StatementReport {
        since: None,
        by_total: vec![
            stat(
                "SELECT a FROM t WHERE a <= $1 AND b > $2 AND c & $3 = $4",
                10,
                10.0,
                10,
            ),
            stat("<insufficient privilege>", 10, 10.0, 10),
            stat("ALTER ROLE app PASSWORD 'x'", 1, 1.0, 0),
        ],
        by_mean: vec![],
    };
    let text = render(&report);
    assert!(
        text.contains("`SELECT a FROM t WHERE a &lt;= $1 AND b &gt; $2 AND c &amp; $3 = $4`"),
        "{text}"
    );
    assert!(text.contains("`&lt;insufficient privilege&gt;`"), "{text}");
    assert!(
        text.contains("`&lt;statement redacted: may hold a credential&gt;`"),
        "{text}"
    );
    let statements: Vec<&str> = text.lines().filter(|l| l.starts_with("    `")).collect();
    assert_eq!(statements.len(), 3, "{text}");
    for line in statements {
        assert!(!line.contains('<') && !line.contains('>'), "{line}");
    }
}

#[test]
fn thousands_groups_by_three() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(1000), "1,000");
    assert_eq!(thousands(1_234_567), "1,234,567");
    assert_eq!(thousands(-12_345), "-12,345");
}

#[test]
fn a_missing_view_is_a_reason_not_an_error() {
    for code in ["42P01", "55000", "42501", "42703"] {
        assert!(reason_for_sqlstate(code).is_some(), "{code}");
    }
    // A connection loss or a timeout is a real failure and stays an error.
    for code in ["08006", "57014", "40001"] {
        assert_eq!(reason_for_sqlstate(code), None, "{code}");
    }
}

/// Against a real Postgres, skipped without `OXY_DATABASE_URL`. A local
/// Postgres usually has no `pg_stat_statements` loaded, which must come back as
/// a reason, never an error; one that has it must give lists that hold the
/// report's rules. Reads only.
#[tokio::test]
async fn the_read_answers_a_report_or_a_reason_against_a_real_postgres() {
    let Ok(url) = std::env::var("OXY_DATABASE_URL") else {
        return;
    };
    let db = sea_orm::Database::connect(&url)
        .await
        .expect("OXY_DATABASE_URL connects");
    match read(&db, 5)
        .await
        .expect("the read never fails on a missing view")
    {
        ReadOutcome::Unavailable(why) => assert!(!why.is_empty()),
        ReadOutcome::Report(report) => {
            assert!(report.by_total.len() <= 5 && report.by_mean.len() <= 5);
            assert!(
                report
                    .by_total
                    .windows(2)
                    .all(|w| w[0].total_ms >= w[1].total_ms)
            );
            assert!(
                report
                    .by_mean
                    .windows(2)
                    .all(|w| w[0].mean_ms >= w[1].mean_ms)
            );
            assert!(report.by_mean.iter().all(|s| s.calls >= MIN_CALLS_FOR_MEAN));
            for s in report.by_total.iter().chain(&report.by_mean) {
                assert!(s.query.chars().count() <= QUERY_CHARS + 1, "{}", s.query);
                assert!(!s.query.contains("pg_stat_statements"), "{}", s.query);
            }
        }
    }
}
