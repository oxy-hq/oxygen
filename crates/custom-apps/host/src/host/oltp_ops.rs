//! `ctx.oltp.{query,exec}` on the host — read or write the app's OWN per-org
//! OLTP schema (`app_<writer>`) on the managed Postgres tenant, and nothing
//! else.
//!
//! This is the write half `ctx.warehouse` could not give an app: for a
//! `postgres_managed` database `ctx.warehouse` resolves the read-only analyst
//! (org-wide read, `raw_*` included), so a write authenticates and then fails
//! `permission denied`. `ctx.oltp` instead resolves the app's **writer** role,
//! whose DML rights are scoped to the one `app_<writer>` schema — narrower on
//! reads (no `raw_*`) and finally writable.
//!
//! SQL naming one of the platform's schemas, `oxy_events` or `oxy_changes` —
//! or setting `search_path` from a value built when it runs — is refused in
//! every environment (`oltp_guard::refuse_platform_schema`): an app publishes
//! through `ctx.events.publish`, and its changes are captured for it.
//!
//! In production, for a build that declares tables under `oltpChanges`, each
//! transaction is signed with who made its changes before the app's statement
//! runs (`oltp_sign`).
//!
//! Fail-closed on the `oltp` capability, and run in a one-shot transaction so
//! parameters are bound (never string-concatenated) and a failed statement
//! rolls back rather than leaving a partial write. Outside production a
//! statement goes to the org's staging branch when it has one, where only a
//! statement reaching outside that database is refused; with none, it is sent
//! only when it is a single read (`env_guard`). Either is decided before any
//! tenant connection is opened.
//!
//! The one-shot transactions of one invocation reuse a tenant connection
//! (`ProjectFunctionHost::oltp_sessions`): the first statement to a target
//! connects, a later one to the byte-identical DSN takes that connection when
//! it is idle, and a concurrent one opens its own. Each statement still gets
//! its own `BEGIN` … `COMMIT`/`ROLLBACK`, prologue and signature; the session
//! is reset in the round trip that ends it; a connection a statement failed,
//! timed out or was cancelled on is closed, never reused; and every one is
//! closed when the invocation ends (`agentic_connector::postgres_tx::sessions`).
//! A publish and `ctx.oltp.tx` still connect for each transaction.

use super::super::data_audit;
use super::{ProjectFunctionHost, enforce_result_byte_cap, with_db_timeout, writer_connection};
use agentic_connector::postgres_tx::SessionTarget;
use agentic_connector::{DatabaseConnector, PostgresConnector, SqlTransaction};
use oxy_custom_apps::write_record::WriteRecord;
use oxy_custom_apps_runtime::env_policy::HostOp;
use oxy_custom_apps_runtime::sql_shape::{QuerySummary, db_query_summary};
use std::sync::Arc;

/// What one statement returned, and the rows it reported.
type StatementOutcome = Result<(serde_json::Value, u64), String>;

impl ProjectFunctionHost {
    /// Dispatch one `ctx.oltp` op — see `FunctionHost::oltp`.
    pub(super) async fn oltp_op(
        &self,
        op: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let host_op = HostOp::sub_op("oltp", op).ok_or_else(|| format!("unknown op '{op}'"))?;
        let writer_name = self.oltp_writer(host_op)?;
        let (sql, params) = Self::oltp_statement(payload)?;
        let schema = self.caps.oltp.schema().unwrap_or_default();
        self.admit_statement(host_op, None, &sql, &schema).await?;
        // In every environment, of what is to be sent: the outbox is reached
        // through `ctx.events.publish` alone.
        super::oltp_guard::refuse_platform_schema(&sql)?;
        let summary = db_query_summary(&sql);
        let conn = self.oltp_connection(writer_name).await?;
        self.record_oltp_read(&conn, &sql).await;
        let mut tx = self.open_statement_tx(host_op, &conn, &summary).await?;
        let outcome = self.run_statement(host_op, &mut *tx, &sql, &params).await;
        match outcome {
            Ok((result, rows)) => {
                // A failed nudge drops `tx`, which rolls it back.
                self.nudge_oltp_changes().await?;
                let started = std::time::Instant::now();
                with_db_timeout("commit", async move {
                    tx.commit().await.map_err(|e| format!("commit failed: {e}"))
                })
                .await?;
                self.nudge_after_slow_commit(started.elapsed()).await;
                self.note_statement_write(&conn.schema, summary, rows).await;
                self.note_committed_sql(&self.oltp_write_site(&conn.schema), &sql)
                    .await;
                enforce_result_byte_cap(&result)?;
                Ok(result)
            }
            Err(e) => {
                // Roll back explicitly; a rollback failure is moot (the dropped
                // connection rolls back anyway) and must not mask the real error.
                let _ = tx.rollback().await;
                let err = format!("{op}: {e}");
                Err(self
                    .held_oltp_error(host_op, err, &conn.schema, &summary)
                    .await)
            }
        }
    }

    /// The one-shot transaction a statement runs in, named for the audit,
    /// outside production `READ ONLY` on a read-only session, and in
    /// production signed for the change stream (`oltp_sign`).
    pub(super) async fn open_statement_tx(
        &self,
        op: HostOp,
        conn: &oxy_oltp::resolver::WriterConnection,
        summary: &QuerySummary,
    ) -> Result<Box<dyn SqlTransaction>, String> {
        let mut tx = with_db_timeout("begin", self.begin_statement_tx(op, conn)).await?;
        data_audit::record_db_span(summary, Some(&conn.schema), None);
        let (trace_id, _) = Self::trace_context();
        // On error `tx` drops here, which closes the connection and rolls the
        // empty transaction back.
        self.read_only_when_held(op, &mut *tx, &conn.schema).await?;
        self.name_session(&mut *tx, trace_id.as_deref()).await?;
        self.sign_oltp_tx(&mut *tx, &conn.schema).await?;
        Ok(tx)
    }

    /// Begin `op`'s transaction: a `ctx.oltp.{query,exec}` statement's on the
    /// connection this invocation keeps for its exact target when that one is
    /// idle, else on a new one; a publish's on its own.
    async fn begin_statement_tx(
        &self,
        op: HostOp,
        conn: &oxy_oltp::resolver::WriterConnection,
    ) -> Result<Box<dyn SqlTransaction>, String> {
        let begun = if matches!(op, HostOp::OltpQuery | HostOp::OltpExec) {
            let target = SessionTarget::from_dsn(&self.oltp_dsn(op, &conn.dsn), conn.verify_tls)
                .map_err(|e| format!("could not build a connection to '{}': {e}", conn.schema))?;
            self.oltp_sessions.begin(&target).await
        } else {
            self.oltp_connector(op, conn)?.begin_transaction().await
        };
        begun.map_err(|e| format!("could not open a transaction: {e}"))
    }

    async fn run_statement(
        &self,
        op: HostOp,
        tx: &mut dyn SqlTransaction,
        sql: &str,
        params: &[serde_json::Value],
    ) -> StatementOutcome {
        let (_, traceparent) = Self::trace_context();
        let tagged = data_audit::commented(sql, &self.identity, traceparent.as_deref());
        match op {
            HostOp::OltpQuery => with_db_timeout("query", async {
                tx.query(&tagged, params).await.map_err(|e| e.to_string())
            })
            .await
            .map(|rows| {
                let n = rows.len() as u64;
                (serde_json::json!({ "rows": rows }), n)
            }),
            HostOp::OltpExec => with_db_timeout("exec", async {
                tx.exec(&tagged, params).await.map_err(|e| e.to_string())
            })
            .await
            .map(|count| (serde_json::json!({ "rowCount": count }), count)),
            other => Err(format!("unknown op '{}'", other.name())),
        }
    }

    /// Buffer a committed write for the invocation's `app.oltp.write` row.
    async fn note_statement_write(&self, schema: &str, summary: QuerySummary, rows: u64) {
        if !data_audit::is_write_verb(&summary.verb) {
            return;
        }
        self.note_write(WriteRecord {
            plane: "oltp",
            namespace: schema.to_string(),
            verb: summary.verb,
            table: summary.table,
            rows: Some(rows),
            statements: 1,
            op: None,
            note: None,
            sent: None,
        })
        .await;
    }

    /// Resolve the app's OLTP writer once per invocation, then reuse it: N
    /// `ctx.oltp` calls and `ctx.oltp.tx` handles cost one control-plane resolve
    /// (a query + decrypt), not N. The isolate drives calls sequentially, so
    /// holding this lock across the first resolve serialises nothing real. The
    /// tenant's status is checked on that first resolve — an invocation is short
    /// enough that a mid-run status change need not be observed. The cached
    /// `WriterConnection` holds the DECRYPTED writer DSN for the rest of the
    /// invocation; that is the same lifetime as the isolate that already drives
    /// this credential, and the host is dropped when the invocation ends, so the
    /// secret's window is not widened. The connections `oltp_sessions` keeps
    /// authenticated with it close by then too.
    ///
    /// Which database is the policy's, decided at admission
    /// (`EnvPolicy::oltp_home`): production's, or the org's staging branch.
    pub(super) async fn oltp_connection(
        &self,
        writer_name: &str,
    ) -> Result<oxy_oltp::resolver::WriterConnection, String> {
        let mut cached = self.oltp_conn.lock().await;
        if let Some(conn) = cached.as_ref() {
            return Ok(conn.clone());
        }
        let home = self.policy.oltp_home();
        let conn = with_db_timeout(
            "resolve",
            writer_connection(&self.db, self.org_id, writer_name, home),
        )
        .await?;
        *cached = Some(conn.clone());
        Ok(conn)
    }

    /// A connector for the resolved writer, opening a read-only session when
    /// `op` is held. Verifies the managed peer's certificate (see
    /// `WriterConnection::verify_tls`); the DSN's `sslmode=require` only
    /// encrypts.
    pub(super) fn oltp_connector(
        &self,
        op: HostOp,
        conn: &oxy_oltp::resolver::WriterConnection,
    ) -> Result<Arc<dyn DatabaseConnector>, String> {
        let dsn = self.oltp_dsn(op, &conn.dsn);
        let connector = PostgresConnector::from_dsn(&dsn, conn.verify_tls)
            .map_err(|e| format!("could not build a connection to '{}': {e}", conn.schema))?;
        Ok(Arc::new(connector))
    }
}
