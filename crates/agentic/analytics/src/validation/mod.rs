//! Validation functions for the three pipeline stages.
//!
//! | Function | Stage | Checks |
//! |---|---|---|
//! | [`validate_specified`] | `specify` | metrics/joins/filters resolve to real columns |
//! | [`validate_solvable`]  | `solve`   | SQL is syntactically sound and tables exist |
//! | [`validate_solved`]    | `execute` | results non-empty, shape matches, values plausible |
//!
//! ## Declarative validation via YAML config
//!
//! Use [`Validator`] to run a user-configured subset of rules. A `validation:`
//! section replaces the default rule set rather than adjusting it, so this one
//! runs outlier detection and no other rule, in any stage:
//!
//! ```yaml
//! validation:
//!   rules:
//!     solved:
//!       - name: outlier_detection
//!         enabled: true
//!         threshold_sigma: 3.0
//!         min_rows: 6
//! ```
//!
//! ```rust,ignore
//! let validator = match &agent_config.validation {
//!     Some(cfg) => Validator::from_config(cfg)?,
//!     None => Validator::default_validator(),
//! };
//! validator.validate_solved(&result, &spec)?;
//! ```

pub mod config;
pub mod registry;
pub mod rule;
pub mod validator;

mod solvable;
mod solved;
mod specified;

pub use config::ValidationConfig;
#[allow(unused_imports)]
pub use registry::RegistryError;
#[allow(unused_imports)]
pub use solvable::validate_solvable;
#[allow(unused_imports)]
pub use solved::validate_solved;
#[allow(unused_imports)]
pub use specified::validate_specified;
pub use validator::Validator;

// Backward-compatible free functions — delegate to Validator::default().

// Shared helper: extract table.column references from a SQL expression

/// Extract all `table.column` references from a SQL expression.
///
/// Handles:
/// - Unquoted identifiers: `table.column`
/// - Backtick-quoted identifiers (DuckDB / MySQL): `` table.`column name` ``
/// - Double-quoted identifiers (PostgreSQL): `"table"."column"`
///
/// Returns an empty `Vec` when the expression contains no qualified
/// references (e.g. `COUNT(*)`).
///
/// Bug-fix #4: double-quoted identifiers (`"col"`) are now handled in
/// addition to backtick-quoted identifiers.
pub(super) fn extract_table_column_refs(expr: &str) -> Vec<(String, String)> {
    let bytes = expr.as_bytes();
    let mut i = 0;
    let mut refs = Vec::new();
    while i < bytes.len() {
        i = scan_from(bytes, i, &mut refs);
    }
    refs
}

/// Look at the byte at `i`, record a reference if a qualified one starts
/// there, and return where scanning resumes.
fn scan_from(bytes: &[u8], i: usize, refs: &mut Vec<(String, String)>) -> usize {
    let Some((table, table_quoted, next_i)) = read_head(bytes, i) else {
        return i + 1;
    };
    if table.is_empty() || bytes.get(next_i) != Some(&b'.') {
        return next_i;
    }
    let after_dot = next_i + 1;
    match read_column(bytes, after_dot, table_quoted) {
        Some((col, col_end)) => {
            if !col.is_empty() {
                refs.push((table.to_lowercase(), col.to_lowercase()));
            }
            col_end
        }
        None => after_dot,
    }
}

/// Read the identifier that may start a reference at `i`: double-quoted or
/// unquoted. Returns `(ident, was_quoted, end_i)`, or `None` when `i` starts
/// neither.
fn read_head(bytes: &[u8], i: usize) -> Option<(String, bool, usize)> {
    match bytes[i] {
        b'"' => {
            let (ident, end) = read_quoted_ident(bytes, i, b'"');
            Some((ident, true, end))
        }
        b if is_ident_start(b) => {
            let (ident, end) = read_unquoted_ident(bytes, i);
            Some((ident, false, end))
        }
        _ => None,
    }
}

/// Read the column after the dot at `at`. A backtick-quoted column is only
/// accepted after an unquoted table.
fn read_column(bytes: &[u8], at: usize, table_quoted: bool) -> Option<(String, usize)> {
    match *bytes.get(at)? {
        b'"' => Some(read_quoted_ident(bytes, at, b'"')),
        b'`' if !table_quoted => Some(read_quoted_ident(bytes, at, b'`')),
        b if is_ident_start(b) => Some(read_unquoted_ident(bytes, at)),
        _ => None,
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Read a quoted identifier (backtick or double-quote) starting at `start`
/// (which points to the opening quote character).  Returns `(ident, end_i)`
/// where `end_i` is the index after the closing quote (or `bytes.len()` if
/// unterminated).
fn read_quoted_ident(bytes: &[u8], start: usize, quote: u8) -> (String, usize) {
    let n = bytes.len();
    let mut i = start + 1; // skip opening quote
    let content_start = i;
    while i < n && bytes[i] != quote {
        i += 1;
    }
    let ident = String::from_utf8_lossy(&bytes[content_start..i]).into_owned();
    if i < n {
        i += 1; // skip closing quote
    }
    (ident, i)
}

/// Read an unquoted identifier starting at `start`.  Returns `(ident, end_i)`.
fn read_unquoted_ident(bytes: &[u8], start: usize) -> (String, usize) {
    let n = bytes.len();
    let mut i = start;
    while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    let ident = String::from_utf8_lossy(&bytes[start..i]).into_owned();
    (ident, i)
}

// Shared test fixtures

#[cfg(test)]
pub(crate) mod test_fixtures {
    use crate::semantic::SemanticCatalog;
    use crate::{
        AnalyticsIntent, AnalyticsResult, QuerySpec, QuestionType, ResultShape, SchemaCatalog,
    };
    use agentic_core::result::CellValue;
    use agentic_core::{QueryResult, QueryRow};

    #[allow(dead_code)]
    pub fn sample_schema_catalog() -> SchemaCatalog {
        SchemaCatalog::new()
            .add_table(
                "orders",
                &["order_id", "customer_id", "revenue", "date", "status"],
            )
            .add_table("customers", &["customer_id", "region", "name"])
            .add_table("products", &["product_id", "category", "price"])
            .add_join_key("orders", "customers", "customer_id")
    }

    /// Returns a [`SemanticCatalog`] with views matching the old schema fixture.
    ///
    /// Views: orders (order_id, customer_id, revenue, date, status),
    ///        customers (customer_id, region, name),
    ///        products (product_id, category, price).
    /// Join: orders ↔ customers via customer_id.
    pub fn sample_catalog() -> SemanticCatalog {
        use crate::airlayer_compat;
        let orders_yaml = r#"
name: orders
description: Order data
table: orders
entities:
  - name: order_pk
    type: primary
    key: order_id
  - name: customer_fk
    type: primary
    key: customer_id
dimensions:
  - name: order_id
    type: number
    expr: order_id
  - name: customer_id
    type: number
    expr: customer_id
  - name: date
    type: date
    expr: date
  - name: status
    type: string
    expr: status
measures:
  - name: revenue
    type: sum
    expr: revenue
"#;
        let customers_yaml = r#"
name: customers
description: Customer dimension
table: customers
entities:
  - name: customer_fk
    type: foreign
    key: customer_id
dimensions:
  - name: customer_id
    type: number
    expr: customer_id
  - name: region
    type: string
    expr: region
  - name: name
    type: string
    expr: name
"#;
        let products_yaml = r#"
name: products
description: Product catalog
table: products
dimensions:
  - name: product_id
    type: number
    expr: product_id
  - name: category
    type: string
    expr: category
  - name: price
    type: number
    expr: price
"#;
        let views = vec![
            airlayer_compat::parse_view_yaml(orders_yaml).unwrap(),
            airlayer_compat::parse_view_yaml(customers_yaml).unwrap(),
            airlayer_compat::parse_view_yaml(products_yaml).unwrap(),
        ];
        let layer = oxy_airlayer_compat::SemanticLayer::new(views, None);
        let dialects = oxy_airlayer_compat::DatasourceDialectMap::with_default(
            oxy_airlayer_compat::Dialect::DuckDB,
        );
        let engine =
            oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, dialects).unwrap();
        SemanticCatalog::from_engine(engine)
    }

    pub fn make_intent() -> AnalyticsIntent {
        AnalyticsIntent {
            raw_question: "What is total revenue by region?".into(),
            summary: "Total revenue broken down by region".into(),
            question_type: QuestionType::Breakdown,
            metrics: vec!["revenue".into()],
            dimensions: vec!["region".into()],
            filters: vec![],
            history: vec![],
            spec_hint: None,
            selected_automation: None,
            semantic_query: Default::default(),
            semantic_confidence: 0.0,
        }
    }

    pub fn make_spec() -> QuerySpec {
        QuerySpec {
            intent: make_intent(),
            resolved_metrics: vec!["orders.revenue".into()],
            resolved_filters: vec![],
            resolved_tables: vec!["orders".into(), "customers".into()],
            join_path: vec![("orders".into(), "customers".into(), "customer_id".into())],
            expected_result_shape: ResultShape::Table {
                columns: vec!["region".into(), "revenue".into()],
            },
            assumptions: vec![],
            solution_source: Default::default(),
            precomputed: None,
            context: None,
            connector_name: "default".to_string(),
            query_request_item: None,
            query_request: None,
            compile_error: None,
        }
    }

    pub fn scalar_result(value: f64) -> AnalyticsResult {
        AnalyticsResult::single(
            QueryResult {
                columns: vec!["total".into()],
                rows: vec![QueryRow(vec![CellValue::Number(value)])],
                total_row_count: 1,
                truncated: false,
            },
            None,
        )
    }

    pub fn series_result(values: &[f64]) -> AnalyticsResult {
        let rows: Vec<QueryRow> = values
            .iter()
            .map(|&v| QueryRow(vec![CellValue::Number(v)]))
            .collect();
        let total_row_count = rows.len() as u64;
        AnalyticsResult::single(
            QueryResult {
                columns: vec!["value".into()],
                rows,
                total_row_count,
                truncated: false,
            },
            None,
        )
    }

    pub fn table_result(columns: Vec<String>, rows: Vec<Vec<CellValue>>) -> AnalyticsResult {
        let total_row_count = rows.len() as u64;
        AnalyticsResult::single(
            QueryResult {
                columns,
                rows: rows.into_iter().map(QueryRow).collect(),
                total_row_count,
                truncated: false,
            },
            None,
        )
    }

    pub fn timeseries_result() -> AnalyticsResult {
        AnalyticsResult::single(
            QueryResult {
                columns: vec!["date".into(), "revenue".into()],
                rows: vec![
                    QueryRow(vec![
                        CellValue::Text("2024-01".into()),
                        CellValue::Number(100.0),
                    ]),
                    QueryRow(vec![
                        CellValue::Text("2024-02".into()),
                        CellValue::Number(120.0),
                    ]),
                    QueryRow(vec![
                        CellValue::Text("2024-03".into()),
                        CellValue::Number(90.0),
                    ]),
                ],
                total_row_count: 3,
                truncated: false,
            },
            None,
        )
    }
}

// Tests for extract_table_column_refs

#[cfg(test)]
mod tests {
    use super::extract_table_column_refs;

    #[test]
    fn extracts_simple_dotted() {
        let refs = extract_table_column_refs("orders.revenue");
        assert_eq!(refs, vec![("orders".into(), "revenue".into())]);
    }

    #[test]
    fn extracts_backtick_quoted_column() {
        let refs = extract_table_column_refs("orders.`gross revenue`");
        assert_eq!(refs, vec![("orders".into(), "gross revenue".into())]);
    }

    /// Bug-fix #4: double-quoted identifiers now extracted correctly.
    #[test]
    fn extracts_double_quoted_identifiers() {
        let refs = extract_table_column_refs(r#""orders"."revenue""#);
        assert_eq!(refs, vec![("orders".into(), "revenue".into())]);
    }

    #[test]
    fn extracts_double_quoted_table_unquoted_col() {
        let refs = extract_table_column_refs(r#""orders".revenue"#);
        assert_eq!(refs, vec![("orders".into(), "revenue".into())]);
    }

    #[test]
    fn extracts_unquoted_table_double_quoted_col() {
        let refs = extract_table_column_refs(r#"orders."revenue""#);
        assert_eq!(refs, vec![("orders".into(), "revenue".into())]);
    }

    #[test]
    fn no_refs_for_count_star() {
        assert!(extract_table_column_refs("COUNT(*)").is_empty());
    }

    #[test]
    fn extracts_multiple_refs() {
        let refs = extract_table_column_refs("orders.revenue + customers.discount");
        assert!(refs.contains(&("orders".into(), "revenue".into())));
        assert!(refs.contains(&("customers".into(), "discount".into())));
    }

    #[test]
    fn lowercases_identifiers() {
        let refs = extract_table_column_refs("Orders.Revenue");
        assert_eq!(refs, vec![("orders".into(), "revenue".into())]);
    }

    /// Every row pins what the function returns today, in order and with
    /// duplicates. Rows marked QUIRK are suspected bugs kept on purpose.
    #[test]
    fn table_of_input_shapes() {
        let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
            ("", vec![]),
            ("orders.revenue", vec![("orders", "revenue")]),
            ("COUNT(*)", vec![]),
            ("COUNT(orders.id)", vec![("orders", "id")]),
            ("SUM(o.a) / SUM(o.b)", vec![("o", "a"), ("o", "b")]),
            // Duplicates are kept.
            ("o.a + o.a", vec![("o", "a"), ("o", "a")]),
            ("ORDERS.Rev", vec![("orders", "rev")]),
            (r#""Orders"."Rev""#, vec![("orders", "rev")]),
            ("orders.`Gross Revenue`", vec![("orders", "gross revenue")]),
            (r#""orders".revenue"#, vec![("orders", "revenue")]),
            (r#"orders."revenue""#, vec![("orders", "revenue")]),
            (r#""a.b".c"#, vec![("a.b", "c")]),
            // QUIRK: three-part names yield only the first two parts.
            ("schema.table.col", vec![("schema", "table")]),
            (r#""s"."t"."c""#, vec![("s", "t")]),
            (r#"a."b"."c""#, vec![("a", "b")]),
            ("a.`b`.c", vec![("a", "b")]),
            // QUIRK: four parts pair up as (1,2) and (3,4).
            ("a.b.c.d", vec![("a", "b"), ("c", "d")]),
            (r#""a"."b"."c"."d""#, vec![("a", "b"), ("c", "d")]),
            // QUIRK: a backtick-quoted table, or a backtick after a quoted
            // table, is not a reference.
            ("`orders`.x", vec![]),
            (r#""orders".`x`"#, vec![]),
            // Empty quoted identifiers yield nothing.
            (r#"orders."""#, vec![]),
            (r#"""."x"#, vec![]),
            (r#""orders"."""#, vec![]),
            ("orders.``", vec![]),
            (r#""a"."#, vec![]),
            // Dot at the end, or followed by something that is no identifier.
            ("orders.", vec![]),
            ("orders. revenue", vec![]),
            ("orders.1x", vec![]),
            ("a..b", vec![]),
            (r#""a" . b"#, vec![]),
            (r#""x"y.z"#, vec![("y", "z")]),
            // Unterminated quotes run to the end of the input.
            (r#""orders"#, vec![]),
            (r#"orders."rev"#, vec![("orders", "rev")]),
            ("orders.`rev", vec![("orders", "rev")]),
            // Numbers and identifiers starting with digits.
            ("1.5", vec![]),
            ("x1.y2", vec![("x1", "y2")]),
            ("_t._c", vec![("_t", "_c")]),
            ("1a.b", vec![("a", "b")]),
            // QUIRK: string literals are not skipped, so a dotted literal
            // counts as a reference.
            ("'o.a'", vec![("o", "a")]),
            ("x = 'a.b' AND c.d > 1", vec![("a", "b"), ("c", "d")]),
            // Non-ASCII letters are not identifier characters unquoted.
            ("caf\u{e9}.x", vec![]),
            ("orders.\u{e9}", vec![]),
            ("\u{e9}.x", vec![]),
            ("\"\u{c9}\".\"\u{dc}\"", vec![("\u{e9}", "\u{fc}")]),
            // Operators, whitespace and punctuation between references.
            ("t.a-u.b", vec![("t", "a"), ("u", "b")]),
            ("t.a\n+\tu.b", vec![("t", "a"), ("u", "b")]),
            ("f(t.a, \"u\".`b`)", vec![("t", "a")]),
            ("t.a.b", vec![("t", "a")]),
        ];
        for (input, want) in cases {
            let want: Vec<(String, String)> = want
                .into_iter()
                .map(|(t, c)| (t.to_string(), c.to_string()))
                .collect();
            assert_eq!(extract_table_column_refs(input), want, "input: {input:?}");
            assert_eq!(
                oracle_extract_table_column_refs(input),
                want,
                "oracle, input: {input:?}"
            );
        }
    }

    /// Exhaustive over a small alphabet: the new code and the pre-refactor
    /// code agree on every string up to length 7.
    #[test]
    fn matches_oracle_on_all_short_strings() {
        let alphabet: [&str; 8] = ["a", "B", "_", "1", ".", "\"", "`", " "];
        let mut inputs = vec![String::new()];
        let mut frontier = vec![String::new()];
        for _ in 0..7 {
            let mut next = Vec::new();
            for prefix in &frontier {
                for ch in alphabet {
                    next.push(format!("{prefix}{ch}"));
                }
            }
            inputs.extend(next.iter().cloned());
            frontier = next;
        }
        for input in inputs {
            assert_eq!(
                extract_table_column_refs(&input),
                oracle_extract_table_column_refs(&input),
                "input: {input:?}"
            );
        }
    }

    // The reference the new code is held to: the branches of the function as it
    // was before the split, with the repeated "read a column, push it" step
    // hoisted into `oracle_push_quoted`.
    fn oracle_extract_table_column_refs(expr: &str) -> Vec<(String, String)> {
        let bytes = expr.as_bytes();
        let mut i = 0;
        let mut refs = Vec::new();
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' {
                i = oracle_quoted_head(bytes, i, &mut refs);
            } else if b.is_ascii_alphabetic() || b == b'_' {
                i = oracle_unquoted_head(bytes, i, &mut refs);
            } else {
                i += 1;
            }
        }
        refs
    }

    fn oracle_has_dot_at(bytes: &[u8], i: usize) -> bool {
        i < bytes.len() && bytes[i] == b'.'
    }

    fn oracle_is_ident_start(bytes: &[u8], i: usize) -> bool {
        i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_')
    }

    fn oracle_push_quoted(
        bytes: &[u8],
        at: usize,
        quote: u8,
        table: &str,
        refs: &mut Vec<(String, String)>,
    ) -> usize {
        let (col, end) = oracle_read_quoted_ident(bytes, at, quote);
        if !col.is_empty() {
            refs.push((table.to_lowercase(), col.to_lowercase()));
        }
        end
    }

    fn oracle_push_unquoted(
        bytes: &[u8],
        at: usize,
        table: &str,
        refs: &mut Vec<(String, String)>,
    ) -> usize {
        let (col, end) = oracle_read_unquoted_ident(bytes, at);
        if !col.is_empty() {
            refs.push((table.to_lowercase(), col.to_lowercase()));
        }
        end
    }

    fn oracle_quoted_head(bytes: &[u8], i: usize, refs: &mut Vec<(String, String)>) -> usize {
        let (ident, next_i) = oracle_read_quoted_ident(bytes, i, b'"');
        if ident.is_empty() || !oracle_has_dot_at(bytes, next_i) {
            return next_i;
        }
        let after_dot = next_i + 1;
        if after_dot < bytes.len() && bytes[after_dot] == b'"' {
            oracle_push_quoted(bytes, after_dot, b'"', &ident, refs)
        } else if oracle_is_ident_start(bytes, after_dot) {
            oracle_push_unquoted(bytes, after_dot, &ident, refs)
        } else {
            after_dot
        }
    }

    fn oracle_unquoted_head(bytes: &[u8], i: usize, refs: &mut Vec<(String, String)>) -> usize {
        let (table, next_i) = oracle_read_unquoted_ident(bytes, i);
        if !oracle_has_dot_at(bytes, next_i) {
            return next_i;
        }
        let after_dot = next_i + 1;
        if after_dot < bytes.len() && bytes[after_dot] == b'`' {
            oracle_push_quoted(bytes, after_dot, b'`', &table, refs)
        } else if after_dot < bytes.len() && bytes[after_dot] == b'"' {
            oracle_push_quoted(bytes, after_dot, b'"', &table, refs)
        } else if oracle_is_ident_start(bytes, after_dot) {
            oracle_push_unquoted(bytes, after_dot, &table, refs)
        } else {
            after_dot
        }
    }

    fn oracle_read_quoted_ident(bytes: &[u8], start: usize, quote: u8) -> (String, usize) {
        let n = bytes.len();
        let mut i = start + 1;
        let content_start = i;
        while i < n && bytes[i] != quote {
            i += 1;
        }
        let ident = String::from_utf8_lossy(&bytes[content_start..i]).into_owned();
        if i < n {
            i += 1;
        }
        (ident, i)
    }

    fn oracle_read_unquoted_ident(bytes: &[u8], start: usize) -> (String, usize) {
        let n = bytes.len();
        let mut i = start;
        while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        let ident = String::from_utf8_lossy(&bytes[start..i]).into_owned();
        (ident, i)
    }
}
