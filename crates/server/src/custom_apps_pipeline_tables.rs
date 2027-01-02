//! The root's side of `GET …/pipelines/{pipeline}/tables`
//! (`oxy_api_custom_apps_operate::pipeline_tables`): what an app
//! environment's pipeline landed in the workspace's Airhouse, read back for
//! staff.
//!
//! - **Which tables.** The resource's state row (`load_resource`) records
//!   every table the resource landed, with its key columns; the schema is the
//!   environment's pipeline schema (`pipeline_page::dataset_for`:
//!   `app_<writer>` in production, `app_<writer>__<env>` elsewhere), and a
//!   `replacing` table's append buffer is in `<schema>_raw`. Nothing the
//!   caller sends reaches SQL but resource names, which must be declared.
//! - **Which key.** The duplicate check groups by the columns that name one
//!   row: the primary key ([`row_identity`]). A `replace_by_parent` table's
//!   merge key names the parent, which many rows share by design, so such a
//!   table is checked by its primary key only when a separate merge key
//!   exists, and otherwise only counted. A root table's key keeps the
//!   manifest's column order when the manifest names the same columns;
//!   otherwise, and for a child, the columns sorted.
//! - **The statements** are built here ([`statements`]) and each is checked
//!   before it is sent ([`admit_statement`]): exactly one statement, a read,
//!   every relation it reads named by schema and in one of the environment's
//!   two schemas. A statement that fails the check is a bug here, and the
//!   request fails (`500`) rather than sending it.
//! - **The credential** is a Reader minted for
//!   [`airhouse::SystemPurpose::PipelineRead`]: it asks for the `read_only`
//!   claim, and the broker refuses a credential Airhouse did not confirm it
//!   for, so no statement on it can write or change a schema. It is not
//!   schema-scoped (Airhouse scopes only a Writer): the check above is what
//!   keeps the reads in the environment's schemas.
//! - **Bounds.** Every statement has [`STATEMENT_TIMEOUT`] and the whole read
//!   [`READ_TIMEOUT`]; a key page returns at most `limit` values (the route
//!   caps it at 10,000) and says when more follow; a duplicate sample at most
//!   [`DUPLICATE_SAMPLE_CAP`].
//! - **Errors** never carry a value: a table Airhouse does not have is marked
//!   `missing`; any other failure is `503 airhouse_read_failed`, naming the
//!   table only.

use std::time::Duration;

use agentic_airway::WriteDisposition;
use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::loader::types::Schema;
use agentic_airway::pages::state::load_resource;
use agentic_core::pipeline_manifest::ResourceSpec;
use airhouse::read_tables::{ReadTables, read_tables};
use airhouse::sql_kind::{ParseDialect, StatementKind, classify};
use async_trait::async_trait;
use axum::http::StatusCode;
use entity::apps;
use oxy_api_custom_apps_functions::pipeline_source::ResolvedPipeline;
use oxy_api_custom_apps_operate::pipeline_tables::{
    DUPLICATE_SAMPLE_CAP, DuplicateKey, KeyPage, PipelineTables, ResourceTables, TableKind,
    TableRead, TablesAsk,
};
use oxy_api_custom_apps_operate::pipelines::ControlRefusal;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// The longest one statement may take.
pub(crate) const STATEMENT_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest the whole read may take: under `oxyc`'s two-minute request
/// timeout, so the caller gets this answer and not its own timeout.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(100);

/// A statement's rows, each cell in Airhouse's text form.
pub(crate) type Rows = Vec<Vec<Option<String>>>;

/// Why a statement did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadFailure {
    /// The relation does not exist.
    Missing,
    /// No connection, no credential, a timeout, or any other error. The text
    /// is for the log and names no value.
    Failed(&'static str),
}

/// The door to Airhouse, so the read is tested without one.
#[async_trait]
pub(crate) trait TableReader: Send + Sync {
    async fn query(&self, workspace_id: Uuid, sql: &str) -> Result<Rows, ReadFailure>;
}

/// Production's reader: the workspace's pooled `pipeline-read` Reader
/// connection, on the analytics pool.
pub(crate) struct AirhouseTableReader;

#[async_trait]
impl TableReader for AirhouseTableReader {
    async fn query(&self, workspace_id: Uuid, sql: &str) -> Result<Rows, ReadFailure> {
        let client = airhouse::tenant::client::tenant_client(
            workspace_id,
            airhouse::UserRole::Reader,
            airhouse::SystemPurpose::PipelineRead,
            airhouse::tenant::read_ttl(),
            airhouse::tenant::client::Pool::Analytics,
        )
        .await
        .map_err(|e| {
            tracing::warn!(target: "pipelines", %workspace_id, error = %e, "pipeline read: no Airhouse connection");
            ReadFailure::Failed("no read-only Airhouse connection")
        })?;
        let answered = tokio::time::timeout(STATEMENT_TIMEOUT, client.simple_query(sql))
            .await
            .map_err(|_| ReadFailure::Failed("the statement timed out"))?;
        match answered {
            Ok(messages) => Ok(text_rows(messages)),
            Err(e) => {
                let text = e
                    .as_db_error()
                    .map_or_else(|| e.to_string(), |db| db.message().to_string())
                    .to_lowercase();
                // The relation alone: a column that is not there (a renamed
                // key) is a failure, not a missing table.
                let relation = text.contains("table with name")
                    || text.contains("schema with name")
                    || text.contains("relation ");
                if relation && text.contains("does not exist") {
                    Err(ReadFailure::Missing)
                } else {
                    Err(ReadFailure::Failed("the statement failed"))
                }
            }
        }
    }
}

fn text_rows(messages: Vec<SimpleQueryMessage>) -> Rows {
    messages
        .into_iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(row) => Some(
                (0..row.len())
                    .map(|i| row.get(i).map(str::to_string))
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

fn refuse(status: StatusCode, code: &'static str, message: impl Into<String>) -> ControlRefusal {
    ControlRefusal::new(status, code, message)
}

/// The read (module docs).
pub(crate) async fn tables(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    pipeline: &str,
    ask: TablesAsk,
) -> Result<PipelineTables, ControlRefusal> {
    let env = environment.name();
    let resolved = crate::custom_apps_pipeline_controls::resolve(db, app, &env, pipeline).await?;
    let named =
        crate::custom_apps_pipeline_controls::named_or_all(&resolved, ask.resources.clone())?;
    let schema = crate::drivers::pipeline_page::dataset_for(&resolved.app_slug, environment)
        .map_err(|e| refuse(StatusCode::CONFLICT, "no_dataset", e))?;
    let landed = landed(db, app, (&env, pipeline), &resolved, &named).await?;
    let plan = Plan {
        schema: &schema,
        ask: &ask,
    };
    let read = read_all(&AirhouseTableReader, resolved.workspace_id, &plan, &landed);
    let resources = tokio::time::timeout(READ_TIMEOUT, read)
        .await
        .map_err(|_| {
            refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "airhouse_read_failed",
                "the Airhouse read took too long; ask for fewer resources",
            )
        })??;
    Ok(PipelineTables {
        pipeline: pipeline.to_string(),
        environment: env,
        schema,
        resources,
    })
}

/// One resource as its state row recorded it.
pub(crate) struct Landed<'a> {
    pub(crate) name: String,
    pub(crate) spec: &'a ResourceSpec,
    /// `None`: nothing landed yet.
    pub(crate) schema: Option<Schema>,
}

async fn landed<'a>(
    db: &DatabaseConnection,
    app: &apps::Model,
    (env, pipeline): (&str, &str),
    resolved: &'a ResolvedPipeline,
    named: &[String],
) -> Result<Vec<Landed<'a>>, ControlRefusal> {
    let pref = PipelineRef::new(app.id, env, pipeline);
    let mut out = Vec::with_capacity(named.len());
    for name in named {
        let Some(spec) = resolved.spec.resources.get(name) else {
            continue;
        };
        let row = load_resource(db, resolved.workspace_id, &pref, name)
            .await
            .map_err(|e| {
                tracing::error!(target: "pipelines", error = %e, "tables: state read failed");
                refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "state_read_failed",
                    "the pipeline's state could not be read; retry shortly",
                )
            })?;
        out.push(Landed {
            name: name.clone(),
            spec,
            schema: row.schema,
        });
    }
    Ok(out)
}

/// What every statement of one read shares.
pub(crate) struct Plan<'a> {
    /// The environment's pipeline schema.
    pub(crate) schema: &'a str,
    pub(crate) ask: &'a TablesAsk,
}

impl Plan<'_> {
    fn raw_schema(&self) -> String {
        format!("{}_raw", self.schema)
    }

    /// The only schemas a statement may read.
    fn allowed(&self) -> [String; 2] {
        [self.schema.to_string(), self.raw_schema()]
    }
}

/// One table to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) schema: String,
    pub(crate) table: String,
    pub(crate) kind: TableKind,
    pub(crate) key: Vec<String>,
}

/// The tables a resource's state row records, in name order, each with its
/// key; a `replacing` table's buffer after it.
pub(crate) fn targets(plan: &Plan<'_>, landed: &Landed<'_>) -> Vec<Target> {
    let Some(schema) = &landed.schema else {
        return Vec::new();
    };
    let mut tables: Vec<_> = schema.tables.values().collect();
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = Vec::new();
    for table in tables {
        let mut landed_key = row_identity(
            &table.write_disposition,
            table.primary_keys(),
            !table.merge_keys().is_empty(),
        );
        landed_key.sort();
        let root = table.parent.is_none();
        let key = if root {
            manifest_order(landed.spec, landed_key)
        } else {
            landed_key
        };
        out.push(Target {
            schema: plan.schema.to_string(),
            table: table.name.clone(),
            kind: if root {
                TableKind::Root
            } else {
                TableKind::Child
            },
            key,
        });
        if table.write_disposition == WriteDisposition::Replacing {
            out.push(Target {
                schema: plan.raw_schema(),
                table: table.name.clone(),
                kind: TableKind::RawBuffer,
                key: Vec::new(),
            });
        }
    }
    out
}

/// The columns that name one row of a table, or none: its primary key. A
/// `replace_by_parent` table's merge key names its parent, whose rows are
/// deleted and put back together, so many rows share it by design. Its
/// primary key names a row only when a separate merge key exists; without
/// one the primary key is the parent scope (Airway's fallback), and the
/// table is only counted.
pub(crate) fn row_identity(
    disposition: &WriteDisposition,
    primary: Vec<&str>,
    has_merge_key: bool,
) -> Vec<String> {
    if *disposition == WriteDisposition::ReplaceByParent && !has_merge_key {
        return Vec::new();
    }
    primary.into_iter().map(str::to_string).collect()
}

/// `landed` in the manifest's order when the manifest names the same columns.
fn manifest_order(spec: &ResourceSpec, landed: Vec<String>) -> Vec<String> {
    let declared = spec.primary_key();
    let mut sorted_declared = declared.to_vec();
    sorted_declared.sort();
    if sorted_declared == landed {
        declared.to_vec()
    } else {
        landed
    }
}

/// `"name"`, with any `"` doubled.
fn quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn relation(t: &Target) -> String {
    format!("{}.{}", quote(&t.schema), quote(&t.table))
}

fn key_list(t: &Target) -> String {
    t.key
        .iter()
        .map(String::as_str)
        .map(quote)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The statements for one table: its counts, then (with a key) its
/// duplicate sample, then (a root with a key, when asked) its key page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statements {
    pub(crate) counts: String,
    pub(crate) duplicates: Option<String>,
    pub(crate) keys: Option<String>,
}

pub(crate) fn statements(plan: &Plan<'_>, t: &Target) -> Statements {
    let from = relation(t);
    if t.key.is_empty() {
        return Statements {
            counts: format!("SELECT count(*) FROM {from}"),
            duplicates: None,
            keys: None,
        };
    }
    let key = key_list(t);
    let counts = format!(
        "SELECT (SELECT count(*) FROM {from}), \
         (SELECT count(*) FROM (SELECT 1 FROM {from} GROUP BY {key}) AS k), \
         (SELECT count(*) FROM (SELECT 1 FROM {from} GROUP BY {key} HAVING count(*) > 1) AS d)"
    );
    let duplicates = format!(
        "SELECT {key}, count(*) FROM {from} GROUP BY {key} HAVING count(*) > 1 \
         ORDER BY count(*) DESC, {key} LIMIT {}",
        DUPLICATE_SAMPLE_CAP + 1
    );
    let keys = (plan.ask.keys && t.kind == TableKind::Root).then(|| {
        format!(
            "SELECT {key} FROM {from} GROUP BY {key} ORDER BY {key} LIMIT {} OFFSET {}",
            u64::from(plan.ask.limit) + 1,
            plan.ask.offset
        )
    });
    Statements {
        counts,
        duplicates: Some(duplicates),
        keys,
    }
}

/// Send `sql` only when it is exactly one read of `allowed` schemas, every
/// relation named by schema (module docs). The reason is for the log.
pub(crate) fn admit_statement(sql: &str, allowed: &[String]) -> Result<(), String> {
    match classify(ParseDialect::DuckDb, sql).as_slice() {
        [StatementKind::Read] => {}
        [_] => return Err("the statement is not a read".into()),
        kinds => return Err(format!("{} statements, not one", kinds.len())),
    }
    let tables = match read_tables(ParseDialect::DuckDb, sql) {
        ReadTables::Sure { tables, .. } => tables,
        ReadTables::Unsure(why) => return Err(format!("cannot say what it reads: {why}")),
    };
    if tables.is_empty() {
        return Err("it reads no table".into());
    }
    for t in &tables {
        let inside = t.catalog.is_none()
            && t.schema
                .as_deref()
                .is_some_and(|s| allowed.iter().any(|a| a == s));
        if !inside {
            return Err(format!(
                "it reads {}.{}, outside the environment's pipeline schemas",
                t.schema.as_deref().unwrap_or("<no schema>"),
                t.table
            ));
        }
    }
    Ok(())
}

/// Every landed resource's tables, read.
pub(crate) async fn read_all(
    reader: &dyn TableReader,
    workspace_id: Uuid,
    plan: &Plan<'_>,
    landed: &[Landed<'_>],
) -> Result<Vec<ResourceTables>, ControlRefusal> {
    let mut out = Vec::with_capacity(landed.len());
    for resource in landed {
        let mut tables = Vec::new();
        for target in targets(plan, resource) {
            tables.push(read_table(reader, workspace_id, plan, target).await?);
        }
        out.push(ResourceTables {
            name: resource.name.clone(),
            disposition: resource.spec.disposition.as_str().to_string(),
            tables,
        });
    }
    Ok(out)
}

/// One statement, checked, then sent. `Ok(None)`: the table is missing.
async fn run(
    reader: &dyn TableReader,
    workspace_id: Uuid,
    plan: &Plan<'_>,
    (target, sql): (&Target, &str),
) -> Result<Option<Rows>, ControlRefusal> {
    if let Err(why) = admit_statement(sql, &plan.allowed()) {
        tracing::error!(target: "pipelines", table = %target.table, "pipeline read refused its own statement: {why}");
        return Err(refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "statement_refused",
            format!(
                "the read of {}.{} was not sent: it failed the host's check",
                target.schema, target.table
            ),
        ));
    }
    match reader.query(workspace_id, sql).await {
        Ok(rows) => Ok(Some(rows)),
        Err(ReadFailure::Missing) => Ok(None),
        Err(ReadFailure::Failed(why)) => {
            tracing::warn!(target: "pipelines", %workspace_id, table = %target.table, "pipeline read failed: {why}");
            Err(refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "airhouse_read_failed",
                format!(
                    "{}.{} could not be read from Airhouse ({why}); retry shortly",
                    target.schema, target.table
                ),
            ))
        }
    }
}

fn number(rows: &Rows, column: usize) -> Option<u64> {
    rows.first()
        .and_then(|r| r.get(column))
        .and_then(|c| c.as_deref())
        .and_then(|c| c.trim().parse().ok())
}

async fn read_table(
    reader: &dyn TableReader,
    workspace_id: Uuid,
    plan: &Plan<'_>,
    target: Target,
) -> Result<TableRead, ControlRefusal> {
    let sql = statements(plan, &target);
    let mut read = TableRead {
        schema: target.schema.clone(),
        table: target.table.clone(),
        kind: target.kind,
        key: target.key.clone(),
        missing: false,
        rows: None,
        distinct_keys: None,
        duplicate_keys: None,
        duplicates: Vec::new(),
        duplicates_truncated: false,
        keys: None,
    };
    let Some(counts) = run(reader, workspace_id, plan, (&target, sql.counts.as_str())).await?
    else {
        read.missing = true;
        return Ok(read);
    };
    read.rows = number(&counts, 0);
    if !target.key.is_empty() {
        read.distinct_keys = number(&counts, 1);
        read.duplicate_keys = number(&counts, 2);
    }
    if let Some(dupes) = &sql.duplicates
        && read.duplicate_keys.unwrap_or(0) > 0
        && let Some(rows) = run(reader, workspace_id, plan, (&target, dupes.as_str())).await?
    {
        let width = target.key.len();
        let mut sample: Vec<DuplicateKey> = rows
            .into_iter()
            .map(|mut row| {
                let n = row.get(width).cloned().flatten();
                row.truncate(width);
                DuplicateKey {
                    key: row,
                    rows: n.and_then(|n| n.trim().parse().ok()).unwrap_or(0),
                }
            })
            .collect();
        read.duplicates_truncated = sample.len() > DUPLICATE_SAMPLE_CAP as usize;
        sample.truncate(DUPLICATE_SAMPLE_CAP as usize);
        read.duplicates = sample;
    }
    if let Some(keys) = &sql.keys
        && let Some(mut values) = run(reader, workspace_id, plan, (&target, keys.as_str())).await?
    {
        let limit = plan.ask.limit as usize;
        let truncated = values.len() > limit;
        values.truncate(limit);
        read.keys = Some(KeyPage {
            offset: plan.ask.offset,
            limit: plan.ask.limit,
            values,
            truncated,
        });
    }
    Ok(read)
}

#[cfg(test)]
#[path = "custom_apps_pipeline_tables_tests.rs"]
mod tests;
