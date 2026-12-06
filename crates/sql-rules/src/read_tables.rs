//! Which tables a read statement reads, or that it cannot say.
//!
//! A function result cache (the reactive read plane) treats [`ReadTables::Sure`]'s
//! `tables` as the complete set of relations a query read, and drops a cached
//! answer when one of them is written. So the one unforgivable answer is `Sure`
//! with a relation missing: everything here leans toward
//! [`ReadTables::Unsure`], which a caller must never read as "no
//! dependencies".
//!
//! **When it is `Sure`.** Exactly one statement, which `sql_kind` classifies as
//! a read and which is a query; every `FROM` item anywhere in it (joins,
//! derived tables, CTE bodies, set operations, scalar, `EXISTS` and `IN`
//! subqueries in any clause, `LATERAL`) is a plain named table or a
//! parenthesized subquery; and nothing in it is a table function,
//! `TABLESAMPLE`, a system catalog, a random-valued call or a call that reads
//! a table it is handed by name. Anything else, SQL the parser refuses, and
//! any shape this module does not name is `Unsure`, with a static reason.
//!
//! **Complete by construction.** The walk is sqlparser's own [`Visitor`],
//! which descends into every node of the tree (it has no skipped fields), so a
//! subquery or table reached through an expression this module never names is
//! still seen. The decisions sit at the visitor's hooks: each statement,
//! query, select, `FROM` item and relation name either matches a shape named
//! below or ends the walk `Unsure`. The query, select and table structs are
//! destructured field by field, so a field a sqlparser upgrade adds is a
//! compile error here rather than a clause nobody looked at.
//!
//! **CTEs.** A single-part name that spells a CTE in scope exactly (same text,
//! same quoting) is that CTE, not a table. Scope is the SQL standard's: a
//! query's own clauses see all its CTEs and every enclosing query's; a CTE
//! body sees only the CTEs before it (and itself, under `RECURSIVE`). So
//! `WITH orders AS (SELECT * FROM orders) SELECT * FROM orders` reads the
//! table `orders`. Every approximation errs toward a table: a CTE spelled with
//! different case or quoting, or a forward reference some dialects allow, is
//! listed as a table, which can only invalidate too often.
//!
//! **Names.** Each part is lowercased unless quoted (Postgres's rule), so a
//! quoted mixed-case name keeps the case a catalog lookup needs. A caller that
//! keys relations case-insensitively lowercases again; two names that then
//! collide can only over-invalidate.
//!
//! **`clock`, `calls` and `operators`.** `clock` is set by a call that reads
//! the time (`now()`, `current_date`, `getdate()`, …) or a literal Postgres
//! reads as the time (`'now'`, `'today'`). `calls` is every function named
//! (deduplicated, names as above), so a caller can look each up for
//! user-defined functions, which this module cannot see into. `operators` is
//! every custom operator used (`a <% b`, `a OPERATOR(s.+) b`), whose
//! function no call names: a caller with no catalog to say what backs it must
//! not trust the read.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use sqlparser::ast::{
    BinaryOperator, Expr, Function, Ident, JoinOperator, ObjectName, ObjectNamePart, Query, Select,
    SetExpr, Statement, TableFactor, TableWithJoins, ValueWithSpan, Visit, Visitor,
};
use sqlparser::dialect::Dialect;
use sqlparser::parser::ParserError;

use crate::sql_kind::{ParseDialect, StatementKind, classify_parsed, parser_dialect};
use crate::sql_parse::{check_relation, with_parsed};

/// The keyword, schema and function names the walk judges by.
#[path = "read_tables_names.rs"]
mod names;
use names::{
    CLOCK_FUNCTIONS, CLOCK_KEYWORDS, CLOCK_LITERALS, is_prefix_keyword, is_random,
    is_sequence_read, is_system_name, reads_by_name,
};

/// A table a query reads, each part lowercased unless it was quoted.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableName {
    pub catalog: Option<String>,
    pub schema: Option<String>,
    pub table: String,
}

/// What a read statement reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadTables {
    /// Every relation the statement can read, sorted and deduplicated.
    Sure {
        tables: Vec<TableName>,
        /// It reads the time, so its answer changes without a write.
        clock: bool,
        /// Every function it calls, sorted and deduplicated.
        calls: Vec<String>,
        /// Every custom operator it uses, as written, sorted and deduplicated.
        operators: Vec<String>,
    },
    /// Cannot say which tables it reads; the reason says why. Never "none".
    Unsure(&'static str),
}

/// The tables `sql`, parsed as `d` speaks it, reads, or [`ReadTables::Unsure`].
pub fn read_tables(d: ParseDialect, sql: &str) -> ReadTables {
    let dialect = parser_dialect(d);
    with_parsed(dialect.as_ref(), sql, |parsed| {
        read_parsed(dialect.as_ref(), sql, &parsed)
    })
    .unwrap_or(ReadTables::Unsure("the SQL nests too deep to check"))
}

fn read_parsed(
    dialect: &dyn Dialect,
    sql: &str,
    parsed: &Result<Vec<Statement>, ParserError>,
) -> ReadTables {
    let statement = match parsed.as_deref() {
        Err(_) => return ReadTables::Unsure("the SQL does not parse"),
        Ok([]) => return ReadTables::Unsure("there is no statement"),
        Ok([statement]) => statement,
        Ok(_) => return ReadTables::Unsure("there is more than one statement"),
    };
    if classify_parsed(dialect, sql, parsed) != [StatementKind::Read] {
        return ReadTables::Unsure("the statement is not a read");
    }
    let Statement::Query(query) = statement else {
        return ReadTables::Unsure("the statement is not a query");
    };
    let mut walk = Walk::default();
    match query.visit(&mut walk) {
        ControlFlow::Break(why) => ReadTables::Unsure(why),
        ControlFlow::Continue(()) => walk.finish(),
    }
}

/// One visit over the query: the CTE scopes it is inside, and what it found.
#[derive(Default)]
struct Walk {
    frames: Vec<Frame>,
    tables: BTreeSet<TableName>,
    calls: BTreeSet<String>,
    operators: BTreeSet<String>,
    clock: bool,
}

/// One query's CTE scope.
struct Frame {
    /// The CTE names its own clauses may mean: the enclosing scope's and all
    /// of its own.
    in_body: Vec<Ident>,
    /// Each of its CTE bodies, by address, with the names visible inside it.
    cte_bodies: Vec<(usize, Vec<Ident>)>,
}

impl Frame {
    fn new(outer: Vec<Ident>, query: &Query) -> Self {
        let ctes: Vec<_> = query.with.iter().flat_map(|w| &w.cte_tables).collect();
        let names: Vec<Ident> = ctes.iter().map(|cte| cte.alias.name.clone()).collect();
        let recursive = query.with.as_ref().is_some_and(|w| w.recursive);
        let cte_bodies = ctes
            .iter()
            .enumerate()
            .map(|(i, cte)| {
                let seen = if recursive { i + 1 } else { i };
                (
                    query_address(&cte.query),
                    [&outer[..], &names[..seen]].concat(),
                )
            })
            .collect();
        Self {
            in_body: [outer, names].concat(),
            cte_bodies,
        }
    }

    /// The names visible where `query` sits inside this one: a CTE body's own
    /// scope, or this query's.
    fn scope_of(&self, query: &Query) -> Vec<Ident> {
        let at = query_address(query);
        self.cte_bodies
            .iter()
            .find(|(body, _)| *body == at)
            .map_or_else(|| self.in_body.clone(), |(_, scope)| scope.clone())
    }
}

/// A query's place in its tree: the visitor walks the same tree by
/// reference, so a CTE body is recognised when it is visited.
fn query_address(query: &Query) -> usize {
    std::ptr::from_ref(query) as usize
}

impl Walk {
    fn finish(self) -> ReadTables {
        ReadTables::Sure {
            tables: self.tables.into_iter().collect(),
            clock: self.clock,
            calls: self.calls.into_iter().collect(),
            operators: self.operators.into_iter().collect(),
        }
    }

    fn enter(&mut self, query: &Query) {
        let outer = self
            .frames
            .last()
            .map_or_else(Vec::new, |parent| parent.scope_of(query));
        self.frames.push(Frame::new(outer, query));
    }

    fn is_cte(&self, name: &ObjectName) -> bool {
        let [ObjectNamePart::Identifier(ident)] = name.0.as_slice() else {
            return false;
        };
        self.frames
            .last()
            .is_some_and(|frame| frame.in_body.contains(ident))
    }

    fn relation(&mut self, name: &ObjectName) -> ControlFlow<&'static str> {
        // Before the CTE check: a CTE spelled `only` must not hide `ONLY t`.
        if is_prefix_keyword(name) {
            return ControlFlow::Break("a keyword stands where a table name should (FROM ONLY t)");
        }
        if self.is_cte(name) {
            return ControlFlow::Continue(());
        }
        match table_name(name) {
            Ok(table) => {
                self.tables.insert(table);
                ControlFlow::Continue(())
            }
            Err(why) => ControlFlow::Break(why),
        }
    }

    fn call(&mut self, function: &Function) -> ControlFlow<&'static str> {
        let Some(parts) = name_parts(&function.name) else {
            return ControlFlow::Break("a function name is computed, not written");
        };
        let lower: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
        let Some(last) = lower.last() else {
            return ControlFlow::Break("a function has no name");
        };
        if is_random(last) {
            return ControlFlow::Break("it calls a random or per-call function");
        }
        if is_system_name(&lower) {
            return ControlFlow::Break("it calls a system catalog function");
        }
        if reads_by_name(last) {
            return ControlFlow::Break(
                "it calls a function that reads a table, file or query it is handed by name",
            );
        }
        self.clock |= CLOCK_FUNCTIONS.contains(&last.as_str());
        self.calls.insert(parts.join("."));
        ControlFlow::Continue(())
    }
}

impl Visitor for Walk {
    type Break = &'static str;

    /// The top statement is a query, walked from below it, so any statement
    /// met is one nested in the query.
    fn pre_visit_statement(&mut self, _statement: &Statement) -> ControlFlow<&'static str> {
        ControlFlow::Break("a statement is nested in the query")
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<&'static str> {
        check_query(query)?;
        self.enter(query);
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<&'static str> {
        self.frames.pop();
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<&'static str> {
        check_select(select)
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<&'static str> {
        check_factor(factor)
    }

    fn pre_visit_relation(&mut self, relation: &ObjectName) -> ControlFlow<&'static str> {
        self.relation(relation)
    }

    /// A filter over a complete walk, not a decision about reads: the visitor
    /// still descends into every expression, so a subquery inside one this
    /// does not name is visited as a query all the same.
    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<&'static str> {
        match expr {
            Expr::Function(function) => self.call(function),
            Expr::Identifier(ident) if ident.quote_style.is_none() => {
                let name = ident.value.to_ascii_lowercase();
                self.clock |= CLOCK_KEYWORDS.contains(&name.as_str());
                ControlFlow::Continue(())
            }
            // `a <% b` and `a OPERATOR(s.+) b` run whatever function backs
            // the operator: listed, for a caller to vouch for.
            Expr::BinaryOp {
                op: op @ (BinaryOperator::Custom(_) | BinaryOperator::PGCustomBinaryOperator(_)),
                ..
            } => {
                self.operators.insert(op.to_string());
                ControlFlow::Continue(())
            }
            Expr::CompoundIdentifier(parts) if is_sequence_read(parts) => {
                ControlFlow::Break("it reads a sequence (seq.NEXTVAL), which changes per call")
            }
            // ClickHouse reads `x IN (t)` with a bare name as `IN (SELECT *
            // FROM t)`; sqlparser sees a list of one column.
            Expr::InList { list, .. }
                if matches!(
                    list.as_slice(),
                    [Expr::Identifier(_) | Expr::CompoundIdentifier(_)]
                ) =>
            {
                ControlFlow::Break("IN (name) may read a table (ClickHouse)")
            }
            _ => ControlFlow::Continue(()),
        }
    }

    /// `'now'::timestamp`, `DATE 'today'`: Postgres reads these as the time.
    fn pre_visit_value(&mut self, value: &ValueWithSpan) -> ControlFlow<&'static str> {
        if let Some(text) = value.clone().into_string() {
            let text = text.trim().to_ascii_lowercase();
            self.clock |= CLOCK_LITERALS.contains(&text.as_str());
        }
        ControlFlow::Continue(())
    }
}

/// The clauses of one query that are not walked as expressions or `FROM`
/// items. Every field is named, so a new one is a compile error.
fn check_query(query: &Query) -> ControlFlow<&'static str> {
    let Query {
        with,
        body,
        order_by: _,
        limit_clause: _,
        fetch: _,
        locks,
        for_clause,
        settings: _,
        format_clause: _,
        pipe_operators,
    } = query;
    if !locks.is_empty() {
        return ControlFlow::Break("FOR UPDATE / FOR SHARE takes row locks");
    }
    if for_clause.is_some() {
        return ControlFlow::Break("a FOR XML / JSON / BROWSE clause");
    }
    if !pipe_operators.is_empty() {
        return ControlFlow::Break("pipe syntax (|>)");
    }
    if with
        .iter()
        .flat_map(|w| &w.cte_tables)
        .any(|cte| cte.from.is_some())
    {
        return ControlFlow::Break("a CTE with a FROM name");
    }
    check_body(body)
}

/// The set-operation tree of one query, down to its selects and nested
/// queries (each visited as a query of its own).
fn check_body(body: &SetExpr) -> ControlFlow<&'static str> {
    match body {
        SetExpr::Select(_) | SetExpr::Query(_) | SetExpr::Values(_) => ControlFlow::Continue(()),
        SetExpr::SetOperation { left, right, .. } => {
            check_body(left)?;
            check_body(right)
        }
        SetExpr::Table(_) => ControlFlow::Break("TABLE t shorthand"),
        _ => ControlFlow::Break("a query body that is not a SELECT, VALUES or set operation"),
    }
}

/// Every field of a select is named, so a new one is a compile error.
fn check_select(select: &Select) -> ControlFlow<&'static str> {
    let Select {
        select_token: _,
        optimizer_hints: _,
        distinct: _,
        select_modifiers: _,
        top: _,
        top_before_distinct: _,
        projection: _,
        exclude: _,
        into,
        from,
        lateral_views,
        prewhere: _,
        selection: _,
        connect_by: _,
        group_by: _,
        cluster_by: _,
        distribute_by: _,
        sort_by: _,
        having: _,
        named_window: _,
        qualify: _,
        window_before_qualify: _,
        value_table_mode: _,
        flavor: _,
    } = select;
    if into.is_some() {
        return ControlFlow::Break("SELECT … INTO writes a table");
    }
    if !lateral_views.is_empty() {
        return ControlFlow::Break("LATERAL VIEW is a table function");
    }
    from.iter().try_for_each(check_joins)
}

/// The joins a `FROM` item chains: the ordinary ones, `APPLY` and `ASOF`,
/// whose right side is a `FROM` item checked on its own. `ARRAY JOIN` (and
/// any join not named) is not.
fn check_joins(from: &TableWithJoins) -> ControlFlow<&'static str> {
    from.joins.iter().try_for_each(|join| {
        if is_plain_join(&join.join_operator) {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break("a join that is not over a table or a subquery")
        }
    })
}

fn is_plain_join(operator: &JoinOperator) -> bool {
    use JoinOperator::*;
    matches!(
        operator,
        Join(_)
            | Inner(_)
            | Left(_)
            | LeftOuter(_)
            | Right(_)
            | RightOuter(_)
            | FullOuter(_)
            | CrossJoin(_)
            | Semi(_)
            | LeftSemi(_)
            | RightSemi(_)
            | Anti(_)
            | LeftAnti(_)
            | RightAnti(_)
            | CrossApply
            | OuterApply
            | AsOf { .. }
            | StraightJoin(_)
    )
}

/// A `FROM` item: a plain named table, a subquery, or a parenthesized join.
/// The table's fields are all named, so a new one is a compile error.
fn check_factor(factor: &TableFactor) -> ControlFlow<&'static str> {
    match factor {
        TableFactor::Table {
            name: _,
            alias: _,
            args,
            with_hints: _,
            version,
            with_ordinality,
            partitions: _,
            json_path,
            sample,
            index_hints: _,
        } => first_refusal(&[
            (args.is_some() || *with_ordinality, "a table function"),
            (sample.is_some(), "TABLESAMPLE"),
            (
                version.is_some(),
                "a time-travel read (AS OF / AT / BEFORE)",
            ),
            (json_path.is_some(), "a JSON path in FROM"),
        ]),
        TableFactor::Derived {
            lateral: _,
            subquery: _,
            alias: _,
            sample,
        } => first_refusal(&[(sample.is_some(), "TABLESAMPLE")]),
        TableFactor::NestedJoin {
            table_with_joins,
            alias: _,
        } => check_joins(table_with_joins),
        _ if is_table_function(factor) => ControlFlow::Break("a table function"),
        _ => ControlFlow::Break("a FROM item that is neither a table nor a subquery"),
    }
}

fn is_table_function(factor: &TableFactor) -> bool {
    matches!(
        factor,
        TableFactor::TableFunction { .. }
            | TableFactor::Function { .. }
            | TableFactor::UNNEST { .. }
            | TableFactor::JsonTable { .. }
            | TableFactor::OpenJsonTable { .. }
            | TableFactor::XmlTable { .. }
    )
}

/// The reason of the first check that refuses, if any does.
fn first_refusal(checks: &[(bool, &'static str)]) -> ControlFlow<&'static str> {
    match checks.iter().find(|(refused, _)| *refused) {
        Some(&(_, why)) => ControlFlow::Break(why),
        None => ControlFlow::Continue(()),
    }
}

/// A relation's name as a [`TableName`], or why it is not a table's.
fn table_name(name: &ObjectName) -> Result<TableName, &'static str> {
    if check_relation(name).is_err() {
        return Err("a FROM name that DuckDB would read as a file");
    }
    let parts = name_parts(name).ok_or("a FROM name is computed, not written")?;
    if parts.iter().any(|p| p.is_empty() || p.starts_with('@')) {
        return Err("a FROM name that is not a table's (empty, or a stage)");
    }
    let lower: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
    if is_system_name(&lower) {
        return Err("it reads a system catalog");
    }
    let mut parts = parts.into_iter();
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(table), None, None, None) => Ok(TableName {
            catalog: None,
            schema: None,
            table,
        }),
        (Some(schema), Some(table), None, None) => Ok(TableName {
            catalog: None,
            schema: Some(schema),
            table,
        }),
        (Some(catalog), Some(schema), Some(table), None) => Ok(TableName {
            catalog: Some(catalog),
            schema: Some(schema),
            table,
        }),
        _ => Err("a name with more than three parts"),
    }
}

/// A name's parts, each lowercased unless quoted; `None` when a part is
/// computed (`IDENTIFIER(…)`).
fn name_parts(name: &ObjectName) -> Option<Vec<String>> {
    name.0
        .iter()
        .map(|part| match part {
            ObjectNamePart::Identifier(ident) => Some(match ident.quote_style {
                Some(_) => ident.value.clone(),
                None => ident.value.to_ascii_lowercase(),
            }),
            ObjectNamePart::Function(_) => None,
        })
        .collect()
}

#[cfg(test)]
#[path = "read_tables_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "read_tables_diff.rs"]
mod diff;

#[cfg(test)]
#[path = "read_tables_prop.rs"]
mod prop;
