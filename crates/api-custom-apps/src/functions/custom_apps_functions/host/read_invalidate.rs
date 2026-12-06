//! The writes an invocation committed, as one [`Invalidation`] (hook H5 of
//! the function read plane, `internal-docs/custom-app-function-read-plane.md`).
//!
//! Every function and every mode: a schedule's write invalidates what a
//! route's `readOnly` function read. The invalidation goes to the process's
//! `RelationInvalidator`, which the composition root injects through
//! `FunctionQueryExecutor::relation_invalidator` (required, with no default).
//!
//! - A statement's targets are `sql_kind::classify`'s (rule 11). A write whose
//!   target cannot be named widens to its schema, or to the whole database on
//!   a warehouse, where no schema is implied. It is never skipped. That covers
//!   unclassified SQL, a write naming no table, and any statement another is
//!   nested in, wherever it sits in a batch (a `WITH` whose data-modifying
//!   CTEs may write more than the one table `classify` names).
//! - A statement may write through code the database defines: a function it
//!   calls (`SELECT app.bump($1)`, `UPDATE t SET n = app.bump(id)`), or code
//!   no call names (an operator, a cast or a domain check of the database's
//!   own). So it widens to its schema too unless it is provably plain: a kept
//!   catalog map says the database runs no code of its own that no call names
//!   (`RelationCatalog::implicit_code`) and that no function the statement
//!   names is one of its own. With no kept map, any call or custom operator
//!   widens. One that names neither is taken as plain then: an OLTP answer
//!   is only kept when a map that saw no such code vetted it (`read_record`),
//!   so code no call names cannot change one. On a session that refuses
//!   writes (a `readOnly` function's)
//!   nothing a statement runs can write. What the map cannot see is listed in
//!   `relation_catalog`'s module doc.
//! - On OLTP (rule 8), a table also widens to its schema when a kept catalog
//!   map says it is not a base table or that a write reaches past it (a
//!   trigger, a rule, a cascading foreign key, row security, or a default,
//!   check or index expression that calls the database's own code), and when
//!   no kept map describes it: the write path reads no catalog.
//! - A schema change (`CREATE`, `ALTER`, `DROP`, `RENAME`, `SELECT INTO`) is
//!   [`Scope::Project`], and drops the project's kept catalog maps. A
//!   migration or a pointer move sends [`project_wide`].
//! - A `ctx.tx` handle's writes count when it commits and are dropped when it
//!   rolls back.
//! - One invalidation per invocation, sent from `end_of_invocation`. A write
//!   that commits after that (a host call outliving a cancel or a timeout) is
//!   sent on its own.

use std::collections::{BTreeSet, HashMap};
use std::ops::ControlFlow;
use std::sync::{Arc, MutexGuard, PoisonError};

use oxy_shared::read_plane::{INVALIDATION_VERSION, Invalidation, Plane, RelationKey, Scope};
use oxy_sql_rules::sql_kind::{ParseDialect, StatementKind, classify_parsed, parser_dialect};
use oxy_sql_rules::sql_parse::with_parsed;
use sqlparser::ast::{BinaryOperator, Expr, Statement, TableFactor, Visit, Visitor};
use uuid::Uuid;

use super::ProjectFunctionHost;
use super::read_record::LAKE_HOME;
use super::relation_catalog::{self, RelationCatalog};

/// What a function's own writes give as the invalidation's `source`.
pub const FUNCTION_SOURCE: &str = "function";

/// Where a write landed: the plane and home its relations are keyed under,
/// the schema an unqualified target is in (`None`: any), how its SQL parses,
/// and whether the session refuses every write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteSite {
    pub plane: Plane,
    pub home: String,
    pub schema: Option<String>,
    pub dialect: ParseDialect,
    /// The session refuses every write (a `readOnly` function's OLTP
    /// session): a read there writes nothing, whatever it calls.
    pub reads_only: bool,
}

impl WriteSite {
    /// The app's own OLTP store: `schema` in the OLTP `home`.
    pub fn oltp(home: &str, schema: &str) -> Self {
        Self {
            plane: Plane::Oltp,
            home: home.to_string(),
            schema: Some(schema.to_string()),
            dialect: ParseDialect::Postgres,
            reads_only: false,
        }
    }

    /// The workspace's Airhouse; `schema` is the one a connection is scoped
    /// to, when it is.
    pub fn lake(schema: Option<&str>) -> Self {
        Self {
            plane: Plane::Lake,
            home: LAKE_HOME.to_string(),
            schema: schema.map(str::to_string),
            dialect: ParseDialect::DuckDb,
            reads_only: false,
        }
    }

    /// A configured warehouse, `database`.
    pub fn warehouse(database: &str, dialect: ParseDialect) -> Self {
        Self {
            plane: Plane::Warehouse,
            home: database.to_string(),
            schema: None,
            dialect,
            reads_only: false,
        }
    }

    /// The scope a kept catalog map of `schema` is under for a write here:
    /// the schema on OLTP; on the lake, the app's own connection's map
    /// (`relation_catalog::app_lake_scope`), which the write goes through.
    pub fn kept_scope(&self, schema: &str) -> String {
        match self.plane {
            Plane::Lake => relation_catalog::app_lake_scope(schema),
            _ => schema.to_string(),
        }
    }

    /// Every relation a write here with no target it can name may reach.
    fn widened(&self) -> RelationKey {
        RelationKey::new(self.plane, &self.home, self.schema.as_deref(), None)
    }
}

/// What committed writes invalidate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub relations: BTreeSet<RelationKey>,
    /// Every cached result of the project.
    pub project: bool,
}

impl Written {
    pub fn absorb(&mut self, other: Written) {
        self.project |= other.project;
        self.relations.extend(other.relations);
    }

    pub fn is_empty(&self) -> bool {
        !self.project && self.relations.is_empty()
    }

    /// The scope to send, `None` when nothing was written.
    pub fn into_scope(self) -> Option<Scope> {
        if self.project {
            Some(Scope::Project)
        } else if self.relations.is_empty() {
            None
        } else {
            Some(Scope::Relations(self.relations.into_iter().collect()))
        }
    }
}

/// The kept catalog map of a schema at the write's site, if any
/// (`relation_catalog::kept`, under [`WriteSite::kept_scope`]).
pub type KeptFor<'a> = &'a dyn Fn(&str) -> Option<Arc<RelationCatalog>>;

/// What `sql`, committed at `site`, invalidates.
pub fn written_by(site: &WriteSite, sql: &str, kept: KeptFor<'_>) -> Written {
    let mut written = Written::default();
    for (kind, calls) in statements(site.dialect, sql) {
        // A statement nested in this one (a data-modifying CTE) may write
        // more than the one target `classify` names.
        let single = calls.as_ref().is_some_and(|calls| !calls.nests());
        let may_write = || calls_may_write(site, calls.as_ref(), kept);
        match kind {
            StatementKind::Read if single && !may_write() => {}
            StatementKind::Write { verb, .. } if changes_schema(&verb) => written.project = true,
            StatementKind::Write { targets, .. } if single && !targets.is_empty() => {
                let keys = targets.iter().map(|t| target_key(site, t, kept));
                written.relations.extend(keys);
                if may_write() {
                    written.relations.insert(site.widened());
                }
            }
            StatementKind::Read | StatementKind::Write { .. } | StatementKind::Unclassified(_) => {
                written.relations.insert(site.widened());
            }
        }
    }
    written
}

/// Each statement of `sql` as `classify` calls it, with the functions it
/// calls: `None` when it did not parse.
fn statements(dialect: ParseDialect, sql: &str) -> Vec<(StatementKind, Option<Calls>)> {
    let parser = parser_dialect(dialect);
    with_parsed(parser.as_ref(), sql, |parsed| {
        let kinds = classify_parsed(parser.as_ref(), sql, &parsed);
        let calls = parsed.iter().flatten().map(|s| Some(Calls::of(s)));
        let calls = calls.chain(std::iter::repeat_with(|| None));
        kinds.into_iter().zip(calls).collect()
    })
    .unwrap_or_else(|too_deep| vec![(StatementKind::Unclassified(too_deep.0), None)])
}

/// Whether a statement at `site` may write through code the database defines:
/// unless the session refuses writes, or the statement is provably plain. A
/// kept map proves it when the database runs no code of its own that no call
/// names and no function the statement names is one of its own. With no kept
/// map, a statement that calls nothing and uses no custom operator is plain:
/// no answer it could change was kept (see the module doc).
fn calls_may_write(site: &WriteSite, calls: Option<&Calls>, kept: KeptFor<'_>) -> bool {
    if site.reads_only {
        return false;
    }
    let Some(calls) = calls else {
        return true;
    };
    match site.schema.as_deref().and_then(kept) {
        Some(map) => {
            map.implicit_code() || calls.named.iter().any(|call| map.is_user_function(call))
        }
        None => calls.unnamed || !calls.named.is_empty(),
    }
}

/// The functions one statement calls: each one it names (in an expression,
/// or as a table in `FROM`), and whether it uses a custom operator (`a <% b`
/// or `a OPERATOR(s.+) b`), whose function no call names. Also how many
/// statements its tree holds, itself included.
#[derive(Debug, Default)]
struct Calls {
    named: Vec<String>,
    unnamed: bool,
    statements: usize,
}

impl Calls {
    fn of(statement: &Statement) -> Self {
        let mut calls = Self::default();
        let _ = statement.visit(&mut calls);
        calls
    }

    /// Whether another statement is nested in this one, wherever it sits:
    /// a CTE's `DELETE … RETURNING`, the `INSERT` a `WITH` leads to.
    fn nests(&self) -> bool {
        self.statements > 1
    }
}

impl Visitor for Calls {
    type Break = ();

    fn pre_visit_statement(&mut self, _statement: &Statement) -> ControlFlow<()> {
        self.statements += 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            Expr::Function(function) => self.named.push(function.name.to_string()),
            Expr::BinaryOp {
                op: BinaryOperator::Custom(_) | BinaryOperator::PGCustomBinaryOperator(_),
                ..
            } => self.unnamed = true,
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::Table {
            name,
            args: Some(_),
            ..
        }
        | TableFactor::Function { name, .. } = factor
        {
            self.named.push(name.to_string());
        }
        ControlFlow::Continue(())
    }
}

/// The relation a write `target` (a name as `classify` renders it) reaches:
/// the table, or on OLTP its whole schema when the catalog cannot vouch that
/// the write stays in that table.
fn target_key(site: &WriteSite, target: &str, kept: KeptFor<'_>) -> RelationKey {
    let mut parts = name_parts(target);
    let table = parts.pop();
    let schema = parts.pop().or_else(|| site.schema.clone());
    let table =
        table.filter(|t| site.plane != Plane::Oltp || stays_in_table(kept, schema.as_deref(), t));
    RelationKey::new(site.plane, &site.home, schema.as_deref(), table.as_deref())
}

/// Whether a kept map says a write to `schema.table` changes that table and
/// nothing else: a base table no write reaches past (`RelationFacts::widens`).
fn stays_in_table(kept: KeptFor<'_>, schema: Option<&str>, table: &str) -> bool {
    schema
        .and_then(kept)
        .and_then(|map| map.facts(schema, table))
        .is_some_and(|facts| facts.base && !facts.widens)
}

/// Whether a write's verb changes what relations are, not what they hold.
fn changes_schema(verb: &str) -> bool {
    let ddl = ["CREATE", "DROP", "RENAME", "SELECT INTO", "COMMENT"];
    ddl.iter().any(|v| verb.starts_with(*v))
        || (verb.starts_with("ALTER")
            && !matches!(verb, "ALTER TABLE DELETE" | "ALTER TABLE UPDATE"))
}

/// A dotted name's parts, each unquoted (`"Sales"."Orders"` is
/// `["Sales", "Orders"]`); a dot inside quotes is part of the name.
fn name_parts(name: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quote: Option<char> = None;
    for c in name.chars() {
        match (quote, c) {
            (None, '"' | '`') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '.') => parts.push(String::new()),
            (_, c) => parts.last_mut().expect("never empty").push(c),
        }
    }
    parts
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Every cached result of `project_id`: what a migration or a pointer move
/// sends (rule 11). `source` names it for the metric (`migration`,
/// `promote`, …).
pub fn project_wide(project_id: Uuid, source: &str) -> Invalidation {
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id,
        source: source.to_string(),
        scope: Scope::Project,
    }
}

/// The invocation's committed writes not yet sent, and each open `ctx.tx`
/// handle's. A std mutex: held for one assignment, never across an await.
#[derive(Debug, Default)]
pub(super) struct Committed {
    written: Written,
    handles: HashMap<u64, Written>,
    /// `end_of_invocation` has sent the invalidation: a later write is sent
    /// on its own.
    announced: bool,
}

impl ProjectFunctionHost {
    /// Where a write on the app's own OLTP store in `schema` lands.
    pub(super) fn oltp_write_site(&self, schema: &str) -> WriteSite {
        WriteSite {
            reads_only: self.reads_only,
            ..WriteSite::oltp(&self.oltp_home_name(), schema)
        }
    }

    /// Where a write to the configured `database` lands: the lake when it is
    /// the workspace's Airhouse, else that warehouse.
    pub(super) fn database_write_site(&self, database: &str) -> WriteSite {
        match self.database_plane(database) {
            (Plane::Lake, _) => WriteSite::lake(None),
            (_, dialect) => WriteSite::warehouse(database, dialect),
        }
    }

    /// What `sql`, committed at `site`, invalidates. A schema change drops
    /// the project's kept catalog maps here.
    fn written_at(&self, site: &WriteSite, sql: &str) -> Written {
        let kept = |schema: &str| {
            relation_catalog::kept(self.project_id, &site.home, &site.kept_scope(schema))
        };
        let written = written_by(site, sql, &kept);
        if written.project {
            relation_catalog::forget(self.project_id);
        }
        written
    }

    /// H5 for one statement that committed on its own: a `ctx.oltp`,
    /// `ctx.warehouse` or `ctx.airhouse` write.
    pub(super) async fn note_committed_sql(&self, site: &WriteSite, sql: &str) {
        let written = self.written_at(site, sql);
        self.note_written(written).await;
    }

    /// H5 for a statement on `ctx.tx` handle `id`: held until the handle
    /// commits.
    pub(super) async fn note_tx_statement(&self, id: u64, sql: &str) {
        let handle = self
            .tx_writes
            .lock()
            .await
            .get(&id)
            .map(|audit| (audit.plane, audit.database.clone()));
        let Some((plane, database)) = handle else {
            return;
        };
        let site = match plane {
            "oltp" => self.oltp_write_site(&database),
            _ => self.database_write_site(&database),
        };
        let written = self.written_at(&site, sql);
        if !written.is_empty() {
            self.committed()
                .handles
                .entry(id)
                .or_default()
                .absorb(written);
        }
    }

    /// H5 at the end of handle `id`: its writes count when it `committed`,
    /// and are dropped when it rolled back.
    pub(super) async fn note_tx_finished(&self, id: u64, committed: bool) {
        let written = self.committed().handles.remove(&id);
        if let (true, Some(written)) = (committed, written) {
            self.note_written(written).await;
        }
    }

    /// H5 at `end_of_invocation`: one invalidation for every write the
    /// invocation committed.
    pub(super) async fn announce_writes(&self) {
        let written = {
            let mut committed = self.committed();
            committed.announced = true;
            std::mem::take(&mut committed.written)
        };
        self.announce(written).await;
    }

    async fn note_written(&self, written: Written) {
        if written.is_empty() {
            return;
        }
        let late = {
            let mut committed = self.committed();
            if committed.announced {
                Some(written)
            } else {
                committed.written.absorb(written);
                None
            }
        };
        if let Some(written) = late {
            self.announce(written).await;
        }
    }

    async fn announce(&self, written: Written) {
        let Some(scope) = written.into_scope() else {
            return;
        };
        let invalidation = Invalidation {
            v: INVALIDATION_VERSION,
            project_id: self.project_id,
            source: FUNCTION_SOURCE.to_string(),
            scope,
        };
        self.query_exec
            .relation_invalidator()
            .invalidate(invalidation)
            .await;
    }

    fn committed(&self) -> MutexGuard<'_, Committed> {
        self.read_plane
            .writes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_splits_on_dots_outside_quotes() {
        assert_eq!(name_parts("app_shop.orders"), ["app_shop", "orders"]);
        assert_eq!(name_parts(r#""Sales"."Or.ders""#), ["Sales", "Or.ders"]);
        assert_eq!(name_parts("db.app.orders"), ["db", "app", "orders"]);
        assert_eq!(name_parts("`proj`.ds.t"), ["proj", "ds", "t"]);
        assert!(name_parts("").is_empty());
    }

    #[test]
    fn schema_changes_are_told_from_data_writes() {
        for verb in [
            "CREATE TABLE",
            "DROP TABLE",
            "ALTER TABLE",
            "RENAME TABLE",
            "SELECT INTO",
            "ALTER",
        ] {
            assert!(changes_schema(verb), "{verb}");
        }
        for verb in [
            "INSERT",
            "UPDATE",
            "DELETE",
            "MERGE",
            "TRUNCATE",
            "COPY",
            "ALTER TABLE DELETE",
        ] {
            assert!(!changes_schema(verb), "{verb}");
        }
    }

    #[test]
    fn nothing_written_sends_nothing() {
        assert!(Written::default().is_empty());
        assert_eq!(Written::default().into_scope(), None);
        let project = Written {
            project: true,
            ..Written::default()
        };
        assert_eq!(project.into_scope(), Some(Scope::Project));
    }
}
