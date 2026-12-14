//! Run a `... CONCURRENTLY ...` statement where the migration session's
//! `lock_timeout` cannot cancel it.
//!
//! # Why this exists
//!
//! The session `oxy migrate` runs every migrator on carries a `lock_timeout`
//! (`OXY_MIGRATION_LOCK_TIMEOUT_SECS`, set as a startup option by
//! `oxy_platform::db::open_migration_pool`), so an `ALTER TABLE` that cannot
//! get its lock fails in seconds instead of queueing every other query on the
//! table behind itself.
//!
//! `CREATE INDEX CONCURRENTLY` and `DROP INDEX CONCURRENTLY` are the opposite
//! case. They take a lock that blocks no reader or writer, and then **wait, by
//! design**, for every transaction that could still see the old state of the
//! table to end. Postgres makes those waits as ordinary lock requests on the
//! other transactions' virtual transaction ids (they show in `pg_locks` as
//! `virtualxid`), and `lock_timeout` "applies separately to each lock
//! acquisition attempt" for a lock "on a table, index, row, or other database
//! object" (Postgres docs, `lock_timeout`). So it applies to them: measured on
//! Postgres 16, a concurrent build behind a transaction older than the timeout
//! is cancelled with `canceling statement due to lock timeout` and leaves an
//! `INVALID` index. A timeout meant for a few seconds of `ALTER TABLE` would
//! fail every concurrent build on a database with one slow transaction.
//!
//! # What it does
//!
//! [`execute`] takes one session out of the migrator's pool, sets
//! `lock_timeout = 0` on it, runs the statement, and puts the session's own
//! value back (`RESET lock_timeout`) before the pool gets it again. If the
//! reset cannot be made the session is closed instead, so a session with the
//! timeout off never serves a later migration. It has to be one pinned
//! session: a `SET` sent through the pool can land on a different connection
//! from the statement after it, and the two cannot travel as one string,
//! because Postgres runs a multi-statement string in a transaction block and
//! refuses `CONCURRENTLY` there.
//!
//! Every other statement of the same migration keeps the timeout: a migration
//! that opts out of its transaction to build an index may also add a column,
//! and that `ALTER TABLE` is exactly what the timeout is for.
//!
//! # Why it is in this crate
//!
//! It is the one leaf all eight migrators already depend on, and the migrators
//! span the platform and agentic stacks, so nothing above the kernel can hold
//! what they share (see `Cargo.toml`). It adds no dependency: the session is
//! sea-orm's own sqlx pool.
//!
//! `crates/tooling/guards`' `migration_index_builds` fails a migration that
//! sends a `CONCURRENTLY` statement any other way.

use sea_orm::sqlx::pool::PoolConnection;
use sea_orm::sqlx::{self, AssertSqlSafe, Postgres};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, RuntimeErr};
use sea_orm_migration::{SchemaManager, SchemaManagerConnection};

/// Run `sql`, one `CREATE INDEX CONCURRENTLY` / `DROP INDEX CONCURRENTLY` /
/// `REINDEX … CONCURRENTLY` statement, on a session of its own with
/// `lock_timeout` off. See the module docs.
///
/// Call it from a migration whose `use_transaction()` returns `Some(false)`.
/// Inside a transaction there is no session to pin and the statement goes to
/// the transaction as written, where Postgres refuses it.
pub async fn execute(manager: &SchemaManager<'_>, sql: &str) -> Result<(), DbErr> {
    let connection = manager.get_connection();
    let SchemaManagerConnection::Connection(db) = connection else {
        return connection.execute_unprepared(sql).await.map(drop);
    };
    if db.get_database_backend() != DbBackend::Postgres {
        return db.execute_unprepared(sql).await.map(drop);
    }
    let session = db
        .get_postgres_connection_pool()
        .acquire()
        .await
        .map_err(|e| DbErr::Conn(RuntimeErr::SqlxError(e.into())))?;
    run_without_lock_timeout(session, sql).await
}

/// `sql` on `session` with `lock_timeout` off, and the session's own value put
/// back whether or not the statement succeeded.
async fn run_without_lock_timeout(
    mut session: PoolConnection<Postgres>,
    sql: &str,
) -> Result<(), DbErr> {
    sqlx::raw_sql("SET lock_timeout = 0")
        .execute(&mut *session)
        .await
        .map_err(exec_err)?;
    // The statement is the migration's own text, as `execute_unprepared` takes it.
    let outcome = sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .execute(&mut *session)
        .await;
    // `RESET` restores the value the session was opened with (its startup
    // option), not the server default, so the timeout is back on.
    if let Err(reset) = sqlx::raw_sql("RESET lock_timeout")
        .execute(&mut *session)
        .await
    {
        tracing::warn!(
            error = %reset,
            "migrations: could not restore lock_timeout on the session a CONCURRENTLY \
             statement ran on; closing it so it is not reused with the timeout off"
        );
        if let Err(close) = session.close().await {
            tracing::debug!(error = %close, "migrations: closing that session failed too");
        }
    }
    outcome.map(drop).map_err(exec_err)
}

fn exec_err(err: sqlx::Error) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(err.into()))
}

/// Against a real Postgres, and skipped without `OXY_DATABASE_URL`: what is
/// under test is what a session holds, which nothing but a session can say.
/// Each test opens a pool of its own with one connection, so "the session
/// afterwards" is the session the statement ran on, and creates nothing but a
/// temporary table, so it shares no state with any other test.
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sea_orm::{ConnectOptions, Database, DatabaseConnection, Statement};

    use super::*;

    /// One session whose own `lock_timeout` is 1500 ms, as the migration pool
    /// sets it: a startup option.
    async fn one_timed_session() -> Option<DatabaseConnection> {
        let url = std::env::var("OXY_DATABASE_URL").ok()?;
        let mut options = ConnectOptions::new(url);
        options
            .max_connections(1)
            .min_connections(0)
            .acquire_timeout(Duration::from_secs(10))
            .map_sqlx_postgres_opts(|o| o.options([("lock_timeout", "1500ms")]));
        Some(
            Database::connect(options)
                .await
                .expect("OXY_DATABASE_URL is set but unreachable"),
        )
    }

    async fn text(db: &DatabaseConnection, sql: &str) -> String {
        db.query_one_raw(Statement::from_string(DbBackend::Postgres, sql))
            .await
            .expect("query")
            .expect("one row")
            .try_get_by_index::<String>(0)
            .expect("a text column")
    }

    #[tokio::test]
    async fn the_statement_runs_with_the_timeout_off_and_the_session_gets_it_back() {
        let Some(db) = one_timed_session().await else {
            return;
        };
        assert_eq!(text(&db, "SHOW lock_timeout").await, "1500ms");

        execute(
            &SchemaManager::new(&db),
            "CREATE TEMP TABLE oxy_lock_timeout_probe AS \
             SELECT current_setting('lock_timeout') AS during",
        )
        .await
        .expect("the probe statement");

        assert_eq!(
            text(&db, "SELECT during FROM oxy_lock_timeout_probe").await,
            "0",
            "the statement must run with lock_timeout off"
        );
        assert_eq!(
            text(&db, "SHOW lock_timeout").await,
            "1500ms",
            "the session must be back on its own timeout before the pool reuses it"
        );
    }

    /// A build that fails (a duplicate key under a unique index, say) must not
    /// leave the session it ran on with the timeout off.
    #[tokio::test]
    async fn a_failed_statement_still_restores_the_timeout() {
        let Some(db) = one_timed_session().await else {
            return;
        };

        let err = execute(&SchemaManager::new(&db), "SELECT 1 / 0")
            .await
            .expect_err("division by zero fails");
        assert!(err.to_string().contains("division by zero"), "{err}");
        assert_eq!(text(&db, "SHOW lock_timeout").await, "1500ms");
    }
}
