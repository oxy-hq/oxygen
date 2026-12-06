//! The lake sweep over a fake lake: which range it reads, and what it
//! announces from what that range changed.

use std::sync::Mutex;

use async_trait::async_trait;
use oxy_custom_apps_data::events::table::{ChangePage, Changed};

use super::*;
use oxy_custom_apps_data::events::table_reader::{Columns, SnapshotRange};

/// A lake holding snapshots `oldest..=newest`, whose changed tables are
/// `tables` for any range.
struct Lake {
    oldest: i64,
    newest: i64,
    /// What `snapshot_at` answers.
    at: Option<i64>,
    tables: Result<Vec<(String, String)>, ReadError>,
    /// Every `changed_tables` range asked, in order.
    asked: Mutex<Vec<(i64, i64)>>,
}

impl Lake {
    fn new(tables: &[(&str, &str)]) -> Self {
        Self {
            oldest: 4,
            newest: 9,
            at: Some(7),
            tables: Ok(tables
                .iter()
                .map(|(s, t)| (s.to_string(), t.to_string()))
                .collect()),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<(i64, i64)> {
        self.asked.lock().unwrap().clone()
    }
}

fn not_asked<T>() -> Result<T, ReadError> {
    Err(ReadError::Failed("the sweep never asks this".into()))
}

#[async_trait]
impl TableReader for Lake {
    async fn snapshots(&self, _: Uuid) -> Result<SnapshotRange, ReadError> {
        Ok(SnapshotRange {
            oldest: self.oldest,
            newest: self.newest,
        })
    }
    async fn snapshot_at(&self, _: Uuid, _: DateTime<Utc>) -> Result<Option<i64>, ReadError> {
        Ok(self.at)
    }
    async fn table_id(&self, _: Uuid, _: &str, _: &str) -> Result<Option<i64>, ReadError> {
        not_asked()
    }
    async fn columns(&self, _: Uuid, _: &str, _: &str) -> Result<Option<Columns>, ReadError> {
        not_asked()
    }
    async fn changed_snapshots(
        &self,
        _: Uuid,
        _: &str,
        _: &str,
        _: i64,
        _: i64,
    ) -> Result<Vec<i64>, ReadError> {
        not_asked()
    }
    async fn changes_at(&self, _: Uuid, _: &str, _: &str, _: i64) -> Result<Changed, ReadError> {
        not_asked()
    }
    async fn change_page(
        &self,
        _: Uuid,
        _: &str,
        _: &str,
        _: i64,
        _: usize,
        _: usize,
    ) -> Result<ChangePage, ReadError> {
        // bca: suppress(nargs) -- the TableReader trait fixes this signature
        not_asked()
    }
    async fn changed_tables(
        &self,
        _: Uuid,
        after: i64,
        upto: i64,
    ) -> Result<Vec<(String, String)>, ReadError> {
        self.asked.lock().unwrap().push((after, upto));
        self.tables.clone()
    }
}

fn lake_key(schema: &str, table: &str) -> RelationKey {
    RelationKey::new(Plane::Lake, "lake", Some(schema), Some(table))
}

fn scope(swept: &Swept) -> Option<&Scope> {
    swept.invalidation.as_ref().map(|i| &i.scope)
}

/// The usage drain's and the event log's writes are the platform's: a range
/// that changed them and an app table announces the app table alone.
#[tokio::test]
async fn only_app_tables_are_announced() {
    let lake = Lake::new(&[
        ("main", "oxy_custom_app_usage"),
        ("oxy_event_log", "events"),
        ("Sales", "Orders"),
    ]);
    let project = Uuid::new_v4();
    let swept = sweep_project(&lake, project, Some(5), Utc::now())
        .await
        .unwrap();
    assert_eq!(swept.newest, 9);
    let invalidation = swept.invalidation.expect("an app table changed");
    assert_eq!(invalidation.project_id, project);
    assert_eq!(invalidation.source, SOURCE);
    assert_eq!(
        invalidation.scope,
        Scope::Lake {
            since: 5,
            newest: 9,
            changed: Some(vec![lake_key("sales", "orders")]),
        }
    );
    assert_eq!(lake.asked(), [(5, 9)]);
}

/// A range in which only the platform wrote sends nothing, and still moves
/// the sweep on.
#[tokio::test]
async fn platform_writes_alone_announce_nothing() {
    let lake = Lake::new(&[
        ("main", "oxy_custom_app_usage"),
        ("oxy_event_log", "events"),
    ]);
    let swept = sweep_project(&lake, Uuid::new_v4(), Some(5), Utc::now())
        .await
        .unwrap();
    assert_eq!(
        swept,
        Swept {
            newest: 9,
            invalidation: None
        }
    );
}

/// Nothing after the last snapshot read: no table is listed.
#[tokio::test]
async fn nothing_new_reads_nothing() {
    let lake = Lake::new(&[("sales", "orders")]);
    let swept = sweep_project(&lake, Uuid::new_v4(), Some(9), Utc::now())
        .await
        .unwrap();
    assert_eq!(swept.invalidation, None);
    assert!(lake.asked().is_empty());
}

/// With nothing announced lately, the range starts at the newest snapshot
/// taken a lookback ago, or before the oldest kept when there is none.
#[tokio::test]
async fn without_a_recent_announcement_the_sweep_reads_back_a_lookback() {
    let lake = Lake::new(&[("sales", "orders")]);
    sweep_project(&lake, Uuid::new_v4(), None, Utc::now())
        .await
        .unwrap();
    assert_eq!(lake.asked(), [(7, 9)]);

    let young = Lake {
        at: None,
        ..Lake::new(&[("sales", "orders")])
    };
    sweep_project(&young, Uuid::new_v4(), None, Utc::now())
        .await
        .unwrap();
    assert_eq!(young.asked(), [(3, 9)]);
}

/// Expired snapshots, a range behind the oldest kept, or a catalog that went
/// back: the tables cannot be listed, so every lake relation is stale.
#[tokio::test]
async fn an_unreadable_range_is_every_lake_relation() {
    let expired = Lake {
        tables: Err(ReadError::SnapshotGone("expired".into())),
        ..Lake::new(&[])
    };
    let swept = sweep_project(&expired, Uuid::new_v4(), Some(5), Utc::now())
        .await
        .unwrap();
    assert!(matches!(
        scope(&swept),
        Some(Scope::Lake {
            since: 5,
            newest: 9,
            changed: None
        })
    ));

    for last in [1, 12] {
        let lake = Lake::new(&[("sales", "orders")]);
        let swept = sweep_project(&lake, Uuid::new_v4(), Some(last), Utc::now())
            .await
            .unwrap();
        assert!(
            matches!(scope(&swept), Some(Scope::Lake { changed: None, .. })),
            "{last}: {swept:?}"
        );
        assert!(lake.asked().is_empty(), "{last}");
    }
}

/// Any other failure is the project's, for the next sweep to try again.
#[tokio::test]
async fn a_failed_read_is_an_error() {
    let lake = Lake {
        tables: Err(ReadError::Failed("down".into())),
        ..Lake::new(&[])
    };
    assert!(
        sweep_project(&lake, Uuid::new_v4(), Some(5), Utc::now())
            .await
            .is_err()
    );
}

/// What a sweep read a project up to is used for one lookback, then
/// forgotten in favour of the clock; another sweep's memory is its own.
#[test]
fn an_announcement_is_remembered_for_one_lookback() {
    let (announced, other) = (Announced::default(), Announced::default());
    let project = Uuid::new_v4();
    let now = Instant::now();
    assert_eq!(announced.last(project, now), None);
    announced.remember(project, 9, now);
    assert_eq!(announced.last(project, now), Some(9));
    assert_eq!(announced.last(project, now + LOOKBACK), None);
    assert_eq!(other.last(project, now), None);
}
