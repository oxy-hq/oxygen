//! The facade over a fake `CameraAirhouse`: which session each entry point
//! opens, and the once-per-process DDL, with no Airhouse.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

use super::*;
use crate::ports::airhouse::{AirhouseSession, CameraAirhouse, QueryError, SessionKind};

/// Records every session opened and every statement sent; refuses DDL when
/// `refuse_ddl` is set.
#[derive(Default)]
struct FakeAirhouse {
    opened: Mutex<Vec<SessionKind>>,
    statements: Arc<Mutex<Vec<(SessionKind, String)>>>,
    refuse_ddl: bool,
    disabled: bool,
}

struct FakeSession {
    kind: SessionKind,
    statements: Arc<Mutex<Vec<(SessionKind, String)>>>,
    refuse: bool,
}

#[async_trait]
impl AirhouseSession for FakeSession {
    async fn simple_query(&self, sql: &str) -> Result<Vec<SimpleQueryMessage>, QueryError> {
        self.statements
            .lock()
            .unwrap()
            .push((self.kind, sql.to_string()));
        if self.refuse {
            return Err(QueryError("[42501] Permission denied".into()));
        }
        Ok(Vec::new())
    }
}

#[async_trait]
impl CameraAirhouse for FakeAirhouse {
    async fn open(
        &self,
        _workspace_id: Uuid,
        kind: SessionKind,
    ) -> Result<Arc<dyn AirhouseSession>, AirhouseError> {
        if self.disabled {
            return Err(AirhouseError::Disabled);
        }
        self.opened.lock().unwrap().push(kind);
        Ok(Arc::new(FakeSession {
            kind,
            statements: Arc::clone(&self.statements),
            refuse: self.refuse_ddl && kind == SessionKind::Schema,
        }))
    }

    fn insert_chunk_rows(&self) -> usize {
        500
    }
}

#[tokio::test]
async fn ingest_runs_the_ddl_once_per_workspace_on_an_admin_session() {
    let fake = FakeAirhouse::default();
    let ws = Uuid::new_v4();

    connect_and_ensure(&fake, ws).await.unwrap();
    connect_and_ensure(&fake, ws).await.unwrap();

    assert_eq!(
        *fake.opened.lock().unwrap(),
        [
            SessionKind::Schema,
            SessionKind::Ingest,
            SessionKind::Ingest
        ],
        "the DDL runs on the first ingest only, and never on the Writer session"
    );
    let statements = fake.statements.lock().unwrap();
    assert_eq!(statements.len(), schema::ALL_DDL.len());
    assert!(statements.iter().all(|(k, _)| *k == SessionKind::Schema));
}

#[tokio::test]
async fn a_refused_ddl_is_a_ddl_error_and_is_retried_next_time() {
    let fake = FakeAirhouse {
        refuse_ddl: true,
        ..FakeAirhouse::default()
    };
    let ws = Uuid::new_v4();

    let err = connect_and_ensure(&fake, ws).await.err().expect("an error");
    assert!(
        matches!(&err, AirhouseError::Ddl(m) if m.starts_with("[42501] Permission denied: ")),
        "{err}"
    );
    // Not marked ensured: the next ingest tries the DDL again.
    let _ = connect_and_ensure(&fake, ws).await;
    let opened = fake.opened.lock().unwrap();
    assert_eq!(
        opened.as_slice(),
        [SessionKind::Schema, SessionKind::Schema]
    );
}

#[tokio::test]
async fn reads_and_retention_open_their_own_sessions_and_run_no_ddl() {
    let fake = FakeAirhouse::default();
    let ws = Uuid::new_v4();

    connect_for_reads(&fake, ws).await.unwrap();
    connect_for_retention(&fake, ws).await.unwrap();

    assert_eq!(
        *fake.opened.lock().unwrap(),
        [SessionKind::Reads, SessionKind::Retention]
    );
    assert!(fake.statements.lock().unwrap().is_empty());
}

#[tokio::test]
async fn disabled_stays_disabled() {
    let fake = FakeAirhouse {
        disabled: true,
        ..FakeAirhouse::default()
    };
    let err = connect_for_reads(&fake, Uuid::new_v4())
        .await
        .err()
        .expect("an error");
    assert!(matches!(err, AirhouseError::Disabled));
}
