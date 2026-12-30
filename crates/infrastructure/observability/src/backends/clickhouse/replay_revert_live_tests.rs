//! The replay index against a real ClickHouse, across a revert.
//!
//! The session-insights fixes (16 Dec 2026) added four columns to
//! `custom_app_replay_chunks` (`hidden_ms`, `visibility`, `field_cont`,
//! `form_done`) with `ADD COLUMN IF NOT EXISTS`, and taught the reads to use
//! them. These tests start from the table as it was before ([`PRE_PR_CREATE`]),
//! write rows the way the binary before the change does (naming only its 46
//! columns, [`PRE_PR_INSERT_COLUMNS`]) and the way this one does, and read
//! them back through the store. So "a revert keeps working, and an old row
//! reads as nothing" is decided by the server, not by matching strings.
//!
//! They need a server: without `OXY_TEST_CLICKHOUSE_URL` each one returns at
//! once, and with `OXY_TEST_REQUIRE_CLICKHOUSE=1` (CI, which runs a ClickHouse
//! service for them) that is a failure instead. Run them with
//!
//! ```text
//! OXY_TEST_CLICKHOUSE_URL=http://localhost:8123 \
//!   cargo nextest run -p oxy-observability --lib -E 'test(replay_revert_live)'
//! ```
//!
//! Each test works in a database of its own and drops it. The reads the
//! console relies on (forms, the heatmap, a recording's chunks, digests)
//! are in [`reads`], on the same harness.

mod reads;

use clickhouse::Row;
use serde::Deserialize;
use uuid::Uuid;

use super::ClickHouseObservabilityStorage;
use crate::session_insights::{AppKey, InsightNoteQuery, SessionInsightsStore};
use crate::types::{
    CustomAppReplayChunkRecord, DeviceBand, FormFieldStats, FormQuery, HeatmapQuery, HeatmapRegion,
    InsightNoteRecord, ReplayClick, ReplayField, ReplayQuery, ReplaySubmit, ReplaySummary,
    VIEWPORT_SCROLLER, replay_visibility,
};

const ORG: &str = "org-1";
const APP_ID: &str = "app-1";
const APP: AppKey<'static> = AppKey {
    org_id: ORG,
    app_id: APP_ID,
};
const MAIN: &str = ".oxy-shell__main";

/// `custom_app_replay_chunks` as origin/main created it before the change
/// (schema.rs at a2cc7652d), frozen: what an existing deployment has.
const PRE_PR_CREATE: &str = "CREATE TABLE custom_app_replay_chunks (
    timestamp DateTime64(3) DEFAULT now64(3), org_id String, app_id String,
    environment LowCardinality(String) DEFAULT 'production', build_id String DEFAULT '',
    recording_id String, session_id String DEFAULT '', user_id String DEFAULT '',
    user_email String DEFAULT '', seq UInt32, object_key String, bytes UInt32 DEFAULT 0,
    events UInt32 DEFAULT 0, first_event_ms Int64 DEFAULT 0, last_event_ms Int64 DEFAULT 0,
    clicks UInt32 DEFAULT 0, rage_clicks UInt32 DEFAULT 0, errors UInt32 DEFAULT 0,
    network_errors UInt32 DEFAULT 0, navigations UInt32 DEFAULT 0, dead_clicks UInt32 DEFAULT 0,
    paths Array(String), user_agent String DEFAULT '', viewport_width UInt32 DEFAULT 0,
    click_paths Array(String), click_x Array(Int32), click_y Array(Int32),
    click_vw Array(UInt32), click_dw Array(UInt32), click_dh Array(UInt32),
    click_el Array(String), click_ms Array(Int64), click_sc Array(String),
    scroll_paths Array(String), scroll_depth Array(UInt8), scroll_vw Array(UInt32),
    ip String DEFAULT '', tags Array(String), field_paths Array(String),
    field_forms Array(String), field_names Array(String), field_ms Array(UInt32),
    field_filled Array(UInt8), field_at Array(Int64), submit_paths Array(String),
    submit_forms Array(String)
) ENGINE = MergeTree() PARTITION BY toDate(timestamp) ORDER BY (org_id, app_id, timestamp)
SETTINGS ttl_only_drop_parts = 1";

/// The columns the binary before the change names in its insert
/// (`ChunkInsertRow` at a2cc7652d), frozen: what a reverted binary writes.
/// Each `name=default`, the value a row here takes when a test does not say.
const PRE_PR_INSERT_COLUMNS: &str = "\
    timestamp=now64(3) org_id='org-1' app_id='app-1' environment='production' build_id='' \
    recording_id='' session_id='' user_id='' user_email='' seq=0 object_key='' bytes=0 \
    events=0 first_event_ms=0 last_event_ms=1000 clicks=0 rage_clicks=0 errors=0 \
    network_errors=0 navigations=0 dead_clicks=0 paths=[] user_agent='' viewport_width=0 \
    click_paths=[] click_x=[] click_y=[] click_vw=[] click_dw=[] click_dh=[] click_el=[] \
    click_ms=[] click_sc=[] scroll_paths=[] scroll_depth=[] scroll_vw=[] ip='' tags=[] \
    field_paths=[] field_forms=[] field_names=[] field_ms=[] field_filled=[] field_at=[] \
    submit_paths=[] submit_forms=[]";

/// [`PRE_PR_INSERT_COLUMNS`] as `(name, default)`, all 46 of them.
fn pre_pr_columns() -> Vec<(&'static str, &'static str)> {
    let columns: Vec<_> = PRE_PR_INSERT_COLUMNS
        .split_whitespace()
        .map(|c| c.split_once('=').expect("name=default"))
        .collect();
    assert_eq!(columns.len(), 46, "the frozen insert names 46 columns");
    columns
}

/// The ClickHouse to test against, or `None` (the test then passes without
/// running) when none is named, unless `OXY_TEST_REQUIRE_CLICKHOUSE=1`.
fn connect(database: &str) -> Option<ClickHouseObservabilityStorage> {
    let Ok(url) = std::env::var("OXY_TEST_CLICKHOUSE_URL") else {
        assert_ne!(
            std::env::var("OXY_TEST_REQUIRE_CLICKHOUSE").as_deref(),
            Ok("1"),
            "OXY_TEST_REQUIRE_CLICKHOUSE=1 but OXY_TEST_CLICKHOUSE_URL is not set"
        );
        return None;
    };
    let user = std::env::var("OXY_TEST_CLICKHOUSE_USER").unwrap_or_else(|_| "default".to_string());
    let password = std::env::var("OXY_TEST_CLICKHOUSE_PASSWORD").unwrap_or_default();
    Some(ClickHouseObservabilityStorage::new(&url, &user, &password, database).unwrap())
}

/// A storage on a database of its own, with nothing in it yet.
pub(super) fn fresh() -> Option<(ClickHouseObservabilityStorage, String)> {
    let database = format!("oxy_replay_revert_{}", Uuid::new_v4().simple());
    connect(&database).map(|storage| (storage, database))
}

pub(super) async fn on_default(storage: &ClickHouseObservabilityStorage, sql: &str) {
    storage
        .client()
        .clone()
        .with_database("default")
        .query(sql)
        .execute()
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The table as a deployment that predates the change has it.
async fn pre_pr_table(storage: &ClickHouseObservabilityStorage, database: &str) {
    on_default(storage, &format!("CREATE DATABASE `{database}`")).await;
    storage
        .client()
        .query(PRE_PR_CREATE)
        .execute()
        .await
        .expect("the pre-change table");
}

/// A deployment of this binary on the current schema.
async fn booted() -> Option<(ClickHouseObservabilityStorage, String)> {
    let (storage, database) = fresh()?;
    storage.ensure_schema().await.expect("schema");
    Some((storage, database))
}

/// One row as the binary before the change writes it: only its 46 columns,
/// each a SQL literal, `set` overriding the defaults by name.
async fn old_binary_row(
    storage: &ClickHouseObservabilityStorage,
    (recording, seq, ago_secs): (&str, u32, u32),
    set: &[(&str, &str)],
) {
    let own = [
        (
            "timestamp",
            format!("now64(3) - INTERVAL {ago_secs} SECOND"),
        ),
        ("recording_id", format!("'{recording}'")),
        ("user_id", format!("'user-{recording}'")),
        ("seq", seq.to_string()),
        ("object_key", format!("'replays/{recording}/{seq}'")),
    ];
    let given = |column: &str| {
        let set = set
            .iter()
            .find(|(c, _)| *c == column)
            .map(|(_, v)| v.to_string());
        set.or_else(|| {
            own.iter()
                .find(|(c, _)| *c == column)
                .map(|(_, v)| v.clone())
        })
    };
    let (names, values): (Vec<&str>, Vec<String>) = pre_pr_columns()
        .into_iter()
        .map(|(column, default)| (column, given(column).unwrap_or(default.to_string())))
        .unzip();
    let sql = format!(
        "INSERT INTO custom_app_replay_chunks ({}) VALUES ({})",
        names.join(", "),
        values.join(", ")
    );
    storage
        .client()
        .query(&sql)
        .execute()
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// One chunk as this binary indexes it, `ago_ms` before now.
fn record(recording: &str, seq: u32, ago_ms: i64) -> CustomAppReplayChunkRecord {
    CustomAppReplayChunkRecord {
        timestamp_ms: chrono::Utc::now().timestamp_millis() - ago_ms,
        org_id: ORG.into(),
        app_id: APP_ID.into(),
        environment: "production".into(),
        build_id: String::new(),
        recording_id: recording.into(),
        session_id: String::new(),
        user_id: format!("user-{recording}"),
        user_email: String::new(),
        seq,
        object_key: format!("replays/{recording}/{seq}"),
        bytes: 0,
        events: 0,
        first_event_ms: 0,
        last_event_ms: 1000,
        clicks: 0,
        rage_clicks: 0,
        errors: 0,
        network_errors: 0,
        navigations: 0,
        dead_clicks: 0,
        paths: Vec::new(),
        user_agent: String::new(),
        viewport_width: 0,
        clicks_at: Vec::new(),
        scrolls: Vec::new(),
        ip: String::new(),
        tags: Vec::new(),
        fields: Vec::new(),
        submits: Vec::new(),
        hidden_ms: 0,
        visibility: replay_visibility::NONE,
    }
}

fn click(scroller: &str, element: &str, doc_height: u32, ms: i64) -> ReplayClick {
    ReplayClick {
        path: "/".into(),
        x: 10,
        y: 20,
        viewport_width: 390,
        doc_width: 390,
        doc_height,
        element: element.into(),
        ms,
        scroller: scroller.into(),
    }
}

fn field(path: &str, name: &str, (ms, filled, at): (u32, bool, i64), cont: bool) -> ReplayField {
    ReplayField {
        path: path.into(),
        form: String::new(),
        field: name.into(),
        ms,
        filled,
        at,
        cont,
    }
}

async fn insert(storage: &ClickHouseObservabilityStorage, chunks: Vec<CustomAppReplayChunkRecord>) {
    storage.insert_replay_chunks(chunks).await.expect("insert");
}

fn replays(hours: u32, limit: u32) -> ReplayQuery {
    ReplayQuery {
        org_id: ORG.into(),
        app_id: APP_ID.into(),
        hours,
        limit,
        ..Default::default()
    }
}

async fn listed(
    storage: &ClickHouseObservabilityStorage,
    query: ReplayQuery,
) -> Vec<ReplaySummary> {
    storage.list_replays(&query).await.expect("list")
}

fn ids(rows: &[ReplaySummary]) -> Vec<&str> {
    rows.iter().map(|r| r.recording_id.as_str()).collect()
}

/// The sequence numbers one chunk read of `rec-long` returns.
async fn seqs(storage: &ClickHouseObservabilityStorage, landed_after_ms: Option<i64>) -> Vec<u32> {
    let chunks = storage
        .get_replay_chunks(APP, "rec-long", landed_after_ms)
        .await;
    chunks.expect("chunks").into_iter().map(|c| c.seq).collect()
}

#[derive(Debug, PartialEq, Deserialize, Row)]
struct ColumnRow {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    default_expression: String,
}

async fn columns(storage: &ClickHouseObservabilityStorage, database: &str) -> Vec<ColumnRow> {
    storage
        .client()
        .query(
            "SELECT name, type, default_expression FROM system.columns \
             WHERE database = ? AND table = 'custom_app_replay_chunks' ORDER BY name",
        )
        .bind(database)
        .fetch_all::<ColumnRow>()
        .await
        .expect("columns")
}

#[derive(Debug, Deserialize, Row)]
struct DefaultKind {
    name: String,
    default_kind: String,
}

/// The columns a binary from before the change does not name that have no
/// default. A reverted binary inserts through clickhouse-rs, whose insert
/// validation (on by default) reads the table and refuses a row when such a
/// column exists; the raw `INSERT` in [`old_binary_row`] would not notice.
async fn unfilled_by_an_old_binary(
    storage: &ClickHouseObservabilityStorage,
    database: &str,
) -> Vec<String> {
    let old: Vec<&str> = pre_pr_columns().into_iter().map(|(c, _)| c).collect();
    let kinds = storage
        .client()
        .query(
            "SELECT name, default_kind FROM system.columns \
             WHERE database = ? AND table = 'custom_app_replay_chunks'",
        )
        .bind(database)
        .fetch_all::<DefaultKind>()
        .await
        .expect("default kinds");
    kinds
        .into_iter()
        .filter(|c| !old.contains(&c.name.as_str()))
        .filter(|c| {
            !matches!(
                c.default_kind.as_str(),
                "DEFAULT" | "MATERIALIZED" | "ALIAS"
            )
        })
        .map(|c| format!("{} ({:?})", c.name, c.default_kind))
        .collect()
}

/// A table from before the change takes the ALTERs on every boot, ends up the
/// shape a fresh table has, and keeps taking rows from both binaries: one
/// written before the deploy, one by a binary put back after it.
#[tokio::test]
async fn an_old_table_takes_the_alters_on_every_boot_and_both_binaries_keep_writing() {
    let Some((storage, database)) = fresh() else {
        return;
    };
    pre_pr_table(&storage, &database).await;
    old_binary_row(&storage, ("rec-before", 0, 7_200), &[]).await;
    storage.ensure_schema().await.expect("first boot");
    storage.ensure_schema().await.expect("second boot");
    old_binary_row(&storage, ("rec-reverted", 0, 60), &[]).await;
    let mut new = record("rec-new", 0, 30_000);
    new.hidden_ms = 1_234;
    new.visibility = replay_visibility::HIDDEN;
    insert(&storage, vec![new]).await;

    let (twin, twin_database) = booted().await.expect("a server, as for the first");
    assert_eq!(
        columns(&storage, &database).await,
        columns(&twin, &twin_database).await,
        "an altered table and a fresh one differ"
    );
    assert_eq!(
        unfilled_by_an_old_binary(&storage, &database).await,
        Vec::<String>::new(),
        "a column the old binary does not name needs a DEFAULT"
    );
    let rows = listed(&storage, replays(24, 10)).await;
    let hidden: Vec<(&str, u64)> = rows
        .iter()
        .map(|r| (r.recording_id.as_str(), r.hidden_ms))
        .collect();
    assert_eq!(
        hidden,
        [("rec-new", 1_234), ("rec-reverted", 0), ("rec-before", 0)]
    );
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
    on_default(&twin, &format!("DROP DATABASE `{twin_database}`")).await;
}

/// A recording that began a few hours before the window is listed whole: its
/// first chunk's width, screens and clicks count. One that ended before the
/// window is not listed (#45).
#[tokio::test]
async fn a_row_near_the_window_start_counts_its_whole_recording() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let hour = 3_600_000;
    let mut opened = record("rec-edge", 0, 25 * hour);
    (opened.viewport_width, opened.clicks, opened.paths) = (390, 2, vec!["/a".into()]);
    let mut later = record("rec-edge", 1, hour);
    (later.clicks, later.paths) = (3, vec!["/b".into()]);
    insert(
        &storage,
        vec![opened, later, record("rec-gone", 0, 30 * hour)],
    )
    .await;

    let rows = listed(&storage, replays(24, 10)).await;
    assert_eq!(
        ids(&rows),
        ["rec-edge"],
        "only a recording seen in the window"
    );
    let row = &rows[0];
    assert_eq!((row.chunks, row.clicks, row.viewport_width), (2, 5, 390));
    assert_eq!(row.paths, ["/a", "/b"]);
    let phones = ReplayQuery {
        band: DeviceBand::Phone,
        ..replays(24, 10)
    };
    assert_eq!(ids(&listed(&storage, phones).await), ["rec-edge"]);
    let facets = storage
        .replay_facets(&replays(24, 10))
        .await
        .expect("facets");
    let devices: Vec<(&str, u64)> = facets
        .devices
        .iter()
        .map(|f| (f.value.as_str(), f.sessions))
        .collect();
    assert_eq!(devices, [("phone", 1)]);
    let people: Vec<&str> = facets.people.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(people, ["user-rec-edge"], "a recording outside the window");
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// "With problems" finds an older troubled session the newest-first cap
/// would have cut (#32).
#[tokio::test]
async fn problems_narrow_the_list_before_it_is_capped() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let hour = 3_600_000;
    let mut trouble = record("rec-trouble", 0, 5 * hour);
    trouble.rage_clicks = 1;
    let mut dead = record("rec-dead", 0, 6 * hour);
    dead.dead_clicks = 2;
    let quiet = (1..=3).map(|h| record(&format!("rec-quiet-{h}"), 0, h * hour));
    insert(&storage, quiet.chain([trouble, dead]).collect()).await;

    let newest = listed(&storage, replays(24, 2)).await;
    assert_eq!(ids(&newest), ["rec-quiet-1", "rec-quiet-2"]);
    let troubled = ReplayQuery {
        problems: true,
        ..replays(24, 10)
    };
    assert_eq!(
        ids(&listed(&storage, troubled).await),
        ["rec-trouble", "rec-dead"]
    );
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}

/// Live leaves out a page whose last visibility state is hidden, even when a
/// chunk without a state (a full buffer sent while hidden) came after it, and
/// reads the page's order, not the order chunks landed in (#11).
#[tokio::test]
async fn live_leaves_out_pages_nobody_is_looking_at() {
    let Some((storage, database)) = booted().await else {
        return;
    };
    let state = |rec: &str, seq, ago_ms, visibility| {
        let mut chunk = record(rec, seq, ago_ms);
        chunk.visibility = visibility;
        chunk
    };
    let (shown, hidden, none) = (
        replay_visibility::VISIBLE,
        replay_visibility::HIDDEN,
        replay_visibility::NONE,
    );
    insert(
        &storage,
        vec![
            state("rec-away", 0, 50_000, shown),
            state("rec-away", 1, 40_000, hidden),
            state("rec-away", 2, 5_000, none),
            state("rec-back", 0, 50_000, hidden),
            state("rec-back", 1, 10_000, shown),
            // A retried hidden chunk that landed after the page came back.
            state("rec-retried", 1, 5_000, hidden),
            state("rec-retried", 2, 15_000, shown),
            // Hidden for longer than the six hours a listing reads, then a
            // full buffer sent while still hidden.
            state("rec-long-hidden", 0, 7 * 3_600_000, shown),
            state("rec-long-hidden", 1, 390 * 60_000, hidden),
            state("rec-long-hidden", 2, 30_000, none),
        ],
    )
    .await;
    old_binary_row(&storage, ("rec-old-binary", 0, 5), &[]).await;

    let mut live: Vec<String> = storage
        .live_replays(APP, "")
        .await
        .expect("live")
        .into_iter()
        .map(|r| r.recording_id)
        .collect();
    live.sort();
    assert_eq!(live, ["rec-back", "rec-old-binary", "rec-retried"]);
    on_default(&storage, &format!("DROP DATABASE `{database}`")).await;
}
