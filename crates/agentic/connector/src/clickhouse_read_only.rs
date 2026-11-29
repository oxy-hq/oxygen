//! `execute_query_read_only` for ClickHouse: model-written SQL on requests
//! that carry the server's `readonly = 1` setting.
//!
//! **The setting.** Every request of this path sends `readonly=1` as a URL
//! parameter, beside the memory guard. ClickHouse enforces it per query
//! ("Permissions for queries"): at 1 it runs reads (`SELECT`, `SHOW`,
//! `DESCRIBE`, `EXISTS`) and refuses `INSERT` (also `INSERT INTO FUNCTION`),
//! `ALTER … UPDATE/DELETE`, `OPTIMIZE`, `TRUNCATE`, every DDL statement,
//! `CREATE TEMPORARY TABLE`, `SET` and any other settings change, the table
//! functions that need `CREATE TEMPORARY TABLE` (`url`, `file`, `s3`,
//! `remote`, `mysql`, `postgresql`, `executable`, …; `numbers` and its kin
//! need nothing and still run), access management and `SYSTEM` statements.
//!
//! **No `SETTINGS` clause, anywhere.** `readonly = 1` refuses a `SETTINGS`
//! clause on the outermost query, but under the analyzer (on by default;
//! 25.8 checked 2026-11-28) a clause on a *subquery* or a `view(…)`
//! body is applied to that subquery without the readonly check:
//! `SELECT * FROM (SELECT getSetting('readonly') SETTINGS readonly = 0)`
//! answers 0, and every model statement here is a subquery. (With
//! `enable_analyzer = 0` the same statement is refused.) `url()` and `file()`
//! were still refused inside such a subquery, but nothing documents why, so
//! the path does not lean on it: before each statement of the sampler runs
//! (the count, the sample, every column's stats query),
//! [`ClickHouseConnector::refuse_settings_clause`] has the server parse that
//! exact text with `EXPLAIN AST`, and refuses it if the tree holds a `Set`
//! node, which is what a `SETTINGS` clause parses to wherever it sits, or if
//! the answer is not a TabSeparated dump rooted at `SelectWithUnionQuery`
//! (the format is pinned with `default_format`). The server's own parser
//! decides, so no quoting or comment trick can hide a clause from it, in the
//! model's SQL or in what the sampler writes around it (a column name).
//!
//! **Confirmed, not assumed.** Before each query (and once before a run, as
//! `read_only_ready`), [`ClickHouseConnector::read_only_probe`] asks the
//! server for `getSetting('readonly')` under the same settings and refuses
//! unless it is 1. A server or proxy that dropped the parameter would
//! otherwise fail open.
//!
//! **The statement.** The SQL reaches the server only inside the sampler's
//! subquery wrappers (`SELECT count() FROM ({sql})` and the like), one
//! statement per HTTP request, so only a query parses; nothing is run for
//! side effects first, as `execute_query` runs a script's leading statements.
//!
//! **What remains**, all reads within the login's own grants: `system` tables
//! it may read, dictionaries (`dictGet`) whose external source an admin
//! configured, and the server-side cost of a heavy query (bounded by the
//! memory guard and the server's own `max_execution_time`). A login whose
//! profile already pins `readonly` may refuse the parameter; that refuses the
//! run, closed, and has not been tested.

use serde_json::Value;

use super::{ChResponse, ClickHouseConnector, result_guard_params};
use crate::connector::{ConnectorError, ExecutionResult, normalize_sql};

/// The read-only path's setting, sent with every one of its requests.
const READ_ONLY: (&str, &str) = ("readonly", "1");

/// What the probe asks: the effective `readonly` under the request's settings.
const CHECK: &str = "SELECT getSetting('readonly')";

/// The parse check's prefix: it is sent before the exact statement that will
/// run, so the server parses the text it then executes.
const EXPLAIN: &str = "EXPLAIN AST ";

/// The parse check's answer format, pinned as a URL setting so a login's
/// `default_format` cannot change it: one node per line, with a newline inside
/// a literal or identifier escaped, so SQL text cannot forge a line.
/// (`TabSeparatedRaw` would not escape it.)
const AST_FORMAT: (&str, &str) = ("default_format", "TabSeparated");

/// The root node of every `EXPLAIN AST` of a `SELECT`.
const AST_ROOT: &str = "SelectWithUnionQuery";

/// What an `EXPLAIN AST` dump says about `SETTINGS` clauses: `None` when the
/// text is not a dump of a `SELECT` (so nothing can be said), else whether a
/// `Set` node, which is what a `SETTINGS` clause parses to, sits anywhere.
fn sets_a_setting(ast: &str) -> Option<bool> {
    let mut lines = ast.lines();
    let root = lines.next()?.split_whitespace().next()?;
    if root != AST_ROOT {
        return None;
    }
    Some(lines.any(|line| line.split_whitespace().next() == Some("Set")))
}

/// Which settings a request carries beside its SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    /// The memory guard only.
    Any,
    /// The memory guard and `readonly = 1`.
    ReadOnly,
}

impl Access {
    pub(super) fn settings(self, max_result_bytes: u64) -> Vec<(&'static str, String)> {
        let mut settings = result_guard_params(max_result_bytes).to_vec();
        if self == Access::ReadOnly {
            settings.push((READ_ONLY.0, READ_ONLY.1.to_string()));
        }
        settings
    }
}

impl ClickHouseConnector {
    pub(super) async fn read_only_query(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        self.read_only_probe().await?;
        self.sample(normalize_sql(sql), sample_limit, Access::ReadOnly)
            .await
    }

    /// One statement of the sampler. On the read-only path it is parse-checked
    /// first, as sent: the count, the sample and each column's stats query,
    /// so text the sampler adds around the model's SQL (a column name from
    /// the result) is checked too.
    pub(super) async fn sample_query(
        &self,
        sql: &str,
        access: Access,
    ) -> Result<ChResponse, ConnectorError> {
        if access == Access::ReadOnly {
            self.refuse_settings_clause(sql).await?;
        }
        self.http_query_as(sql, access).await
    }

    /// `Err` unless the server parses `sql` as a `SELECT` with no `SETTINGS`
    /// clause anywhere (see the module docs). Fails closed on any answer that
    /// is not an AST dump.
    async fn refuse_settings_clause(&self, sql: &str) -> Result<(), ConnectorError> {
        let ast = self.http_text(&format!("{EXPLAIN}{sql}")).await?;
        match sets_a_setting(&ast) {
            Some(false) => Ok(()),
            Some(true) => Err(ConnectorError::query_failed(
                sql,
                "a read-only query may not carry a SETTINGS clause (ClickHouse applies one on \
                 a subquery without its readonly check); remove the SETTINGS clause",
            )),
            None => Err(ConnectorError::query_failed(
                sql,
                "the read-only parse check got an answer that is not an EXPLAIN AST dump, so \
                 the query was not run",
            )),
        }
    }

    /// POST `sql` under the read-only settings and return the body as text.
    /// No `FORMAT` is appended: on `EXPLAIN` it would bind to the explained
    /// query, so the format is pinned by [`AST_FORMAT`] instead.
    async fn http_text(&self, sql: &str) -> Result<String, ConnectorError> {
        let mut settings = Access::ReadOnly.settings(self.max_result_bytes);
        settings.push((AST_FORMAT.0, AST_FORMAT.1.to_string()));
        let response = self
            .client
            .post(&self.url)
            .query(&settings)
            .header("X-ClickHouse-User", &self.user)
            .header("X-ClickHouse-Key", &self.password)
            .header("X-ClickHouse-Database", &self.database)
            .body(sql.to_string())
            .send()
            .await
            .map_err(|e| ConnectorError::query_failed(sql, e.to_string()))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| ConnectorError::query_failed(sql, e.to_string()))?;
        if !status.is_success() {
            return Err(ConnectorError::query_failed(
                sql,
                format!("HTTP {status}: {text}"),
            ));
        }
        Ok(text)
    }

    /// `Err` unless the server reports `readonly = 1` under the read-only
    /// path's settings.
    pub(super) async fn read_only_probe(&self) -> Result<(), ConnectorError> {
        let resp: ChResponse = self.http_query_as(CHECK, Access::ReadOnly).await?;
        let mode = resp.data.first().and_then(|r| r.first());
        if confirms_read_only(mode) {
            return Ok(());
        }
        let mode = mode.map_or_else(|| "missing".to_string(), Value::to_string);
        Err(ConnectorError::Other(format!(
            "the server did not apply readonly = 1 (readonly = {mode}), so the query was not run"
        )))
    }
}

/// JSONCompact writes a `UInt64` as a string by default, and as a number
/// with `output_format_json_quote_64bit_integers = 0`.
fn confirms_read_only(mode: Option<&Value>) -> bool {
    match mode {
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        Some(Value::String(s)) => s == "1",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use wiremock::matchers::{body_string, body_string_contains, method, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::connector::DatabaseConnector;

    fn answer(cell: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_string(format!(
            r#"{{"meta":[{{"name":"c","type":"UInt64"}}],"data":[[{cell}]],"rows":1}}"#
        ))
    }

    async fn connector(server: &MockServer) -> ClickHouseConnector {
        ClickHouseConnector::new(server.uri(), "u".into(), "p".into(), "db".into())
            .await
            .expect("new does no I/O")
    }

    #[test]
    fn only_the_read_only_access_sends_readonly() {
        let any = Access::Any.settings(7);
        assert!(!any.iter().any(|(k, _)| *k == "readonly"), "{any:?}");
        let ro = Access::ReadOnly.settings(7);
        assert!(ro.contains(&("readonly", "1".to_string())), "{ro:?}");
        assert!(
            ro.contains(&("max_result_bytes", "7".to_string())),
            "{ro:?}"
        );
    }

    #[tokio::test]
    async fn a_clickhouse_connector_has_a_read_only_path() {
        let server = MockServer::start().await;
        assert!(connector(&server).await.supports_read_only());
    }

    #[tokio::test]
    async fn readiness_passes_only_when_the_server_reports_readonly_1() {
        for (cell, ok) in [
            (r#""1""#, true),
            ("1", true),
            (r#""0""#, false),
            (r#""2""#, false),
            ("null", false),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(query_param("readonly", "1"))
                .and(body_string(format!("{CHECK} FORMAT JSONCompact")))
                .respond_with(answer(cell))
                .mount(&server)
                .await;
            let ready = connector(&server).await.read_only_ready().await;
            assert_eq!(ready.is_ok(), ok, "readonly = {cell}: {ready:?}");
        }
    }

    /// The server refusing the probe (a login whose profile forbids the
    /// setting, an outage) refuses the run.
    #[tokio::test]
    async fn readiness_fails_closed_when_the_probe_fails() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(500).set_body_string("Code: 164. READONLY"))
            .mount(&server)
            .await;
        let c = connector(&server).await;
        assert!(c.read_only_ready().await.is_err());
        assert!(c.execute_query_read_only("SELECT 1", 10).await.is_err());
    }

    /// A query is not sent when the probe does not confirm `readonly = 1`.
    #[tokio::test]
    async fn a_query_is_not_sent_unless_readonly_is_confirmed() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(answer(r#""0""#))
            .mount(&server)
            .await;
        let c = connector(&server).await;
        assert!(c.execute_query_read_only("SELECT 1", 10).await.is_err());
        let sent = server.received_requests().await.unwrap();
        assert_eq!(sent.len(), 1, "only the probe was sent");
    }

    /// The answer to every parse check: a dump with no `Set` node.
    const AST_CLEAN: &str = "SelectWithUnionQuery (children 1)
 ExpressionList (children 1)
  SelectQuery (children 1)
   ExpressionList (children 1)
    Literal UInt64_1
";

    /// `EXPLAIN AST` of `SELECT * FROM (SELECT 1 AS a SETTINGS readonly = 0)`
    /// on ClickHouse 25.8.
    const AST_WITH_SETTINGS: &str = "SelectWithUnionQuery (children 1)
 ExpressionList (children 1)
  SelectQuery (children 2)
   ExpressionList (children 1)
    Asterisk
   TablesInSelectQuery (children 1)
    TablesInSelectQueryElement (children 1)
     TableExpression (children 1)
      Subquery (children 1)
       SelectWithUnionQuery (children 1)
        ExpressionList (children 1)
         SelectQuery (children 2)
          ExpressionList (children 1)
           Literal UInt64_1 (alias a)
          Set
";

    /// Parse checks (pinned to TabSeparated) answer `ast`; every other
    /// request carrying `readonly=1` answers `readonly = 1` / one row.
    async fn server_answering_explain(ast: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(query_param("readonly", "1"))
            .and(query_param("default_format", "TabSeparated"))
            .and(body_string_contains(EXPLAIN))
            .respond_with(ResponseTemplate::new(200).set_body_string(ast))
            .with_priority(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(query_param("readonly", "1"))
            .respond_with(answer(r#""1""#))
            .mount(&server)
            .await;
        server
    }

    /// The server answers only requests that carry `readonly=1`, so a
    /// successful run shows every request of the path carried it; the model's
    /// SQL (here a write) reached the server only inside a `SELECT`, never run
    /// for its side effects; and each statement was parse-checked, as sent,
    /// before it ran. `read_only_backstop_clickhouse` shows a real ClickHouse
    /// refusing the writes.
    #[tokio::test]
    async fn every_statement_carries_readonly_and_is_parsed_before_it_runs() {
        let server = server_answering_explain(AST_CLEAN).await;
        let c = connector(&server).await;
        c.execute_query_read_only("INSERT INTO t VALUES (1);", 10)
            .await
            .expect("every request carried readonly=1");
        let bodies: Vec<String> = server
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .map(|r| String::from_utf8(r.body).unwrap())
            .collect();
        let ran: Vec<&String> = bodies
            .iter()
            .filter(|b| !b.starts_with(EXPLAIN) && **b != format!("{CHECK} FORMAT JSONCompact"))
            .collect();
        assert!(ran.len() >= 3, "count, sample, stats: {bodies:?}");
        for body in ran {
            assert!(body.starts_with("SELECT "), "{body}");
            assert!(
                body.contains("FROM (INSERT INTO t VALUES (1))"),
                "unwrapped: {body}"
            );
            let statement = body.strip_suffix(" FORMAT JSONCompact").unwrap();
            let checked = format!("{EXPLAIN}{statement}");
            assert!(bodies.contains(&checked), "ran unchecked: {body}");
        }
    }

    #[test]
    fn a_set_node_anywhere_is_a_settings_clause() {
        assert_eq!(sets_a_setting(AST_WITH_SETTINGS), Some(true));
        let without = AST_WITH_SETTINGS.replace("          Set\n", "");
        assert_eq!(sets_a_setting(&without), Some(false));
        // Text that only mentions the word is not a node.
        let mentions = "SelectWithUnionQuery (children 1)\n Literal \\'Set\\' (alias Set)\n \
                        Identifier Set\n";
        assert_eq!(sets_a_setting(mentions), Some(false));
    }

    /// An answer that is not a TabSeparated dump of a `SELECT` says nothing,
    /// so the check cannot pass on it.
    #[test]
    fn an_answer_that_is_not_an_ast_dump_says_nothing() {
        for answer in [
            "",
            r#"{"explain":"SelectWithUnionQuery (children 1)"}"#,
            r#"{"meta":[{"name":"c","type":"UInt64"}],"data":[["1"]],"rows":1}"#,
            "│ SelectWithUnionQuery (children 1) │",
        ] {
            assert_eq!(sets_a_setting(answer), None, "{answer}");
        }
    }

    /// A statement the server parses with a `SETTINGS` clause is refused
    /// before anything but the probe and the parse is sent.
    #[tokio::test]
    async fn a_settings_clause_is_refused_before_the_query_runs() {
        let server = server_answering_explain(AST_WITH_SETTINGS).await;
        let c = connector(&server).await;
        let err = c
            .execute_query_read_only("SELECT 1 AS a SETTINGS readonly = 0", 10)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("SETTINGS clause"), "{err}");
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    /// A parse check answered in another format (a login's `default_format`
    /// that won over the pinned one, a rewriting proxy) refuses the query.
    #[tokio::test]
    async fn a_parse_check_answered_as_json_refuses_the_query() {
        let server =
            server_answering_explain(r#"{"explain":"SelectWithUnionQuery (children 1)"}"#).await;
        let c = connector(&server).await;
        let err = c.execute_query_read_only("SELECT 1", 10).await.unwrap_err();
        assert!(err.to_string().contains("not an EXPLAIN AST dump"), "{err}");
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}
