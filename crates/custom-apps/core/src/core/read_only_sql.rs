//! The custom-app data plane's read-only SQL gate and its row cap: what a
//! bundle's `POST /projects/{project_id}/query` (`oxy-api-custom-apps-agent`'s
//! `data_plane::query`) and an Oxy Function's `ctx.query`
//! (`oxy-api-custom-apps`' `function_query`) both run before a statement
//! reaches a warehouse, so the safety rules cannot drift between the two.
//!
//! Down from `oxy_api_custom_apps::data_plane::query` in domain CA3
//! (2026-12-02), when the query route and the function seam's executor went
//! to sibling crates. Pure: no connector, no request.

/// Wrap `sql` in `SELECT * FROM (...) AS oxy_proxy_query LIMIT {max_rows}`.
///
/// Trailing semicolons (and surrounding whitespace) are stripped first so that
/// `SELECT 1;` doesn't produce `SELECT * FROM (SELECT 1;) AS …`, which most
/// warehouses reject.
pub fn wrap_with_limit(sql: &str, max_rows: usize) -> String {
    let sql_trimmed = sql.trim_end().trim_end_matches(';').trim_end();
    format!("SELECT * FROM (\n{sql_trimmed}\n) AS oxy_proxy_query LIMIT {max_rows}")
}

// ── SELECT/WITH guard ─────────────────────────────────────────────────────────

/// Returns `true` if the SQL starts (modulo leading whitespace and `--`/`/* */`
/// comments) with SELECT or WITH **and** contains no statement terminator
/// after stripping string literals. Defense against bundles trying to execute
/// writes through the read proxy.
///
/// The first-token check alone is bypassable via multi-statement input like
/// `SELECT 1; DROP TABLE x`. Some warehouses (DuckDB at least) parse multiple
/// statements when given them. The outer-LIMIT wrap in `wrap_with_limit`
/// makes this unreachable for warehouses that disallow subquery-internal
/// semicolons (BigQuery, Snowflake), but DuckDB and ClickHouse have their
/// own multi-statement semantics — we don't want to depend on per-warehouse
/// parser quirks for security. So: reject any unquoted `;` in the SQL after
/// string literals are stripped.
pub fn is_read_only_sql(sql: &str) -> bool {
    let stripped = strip_leading_comments_and_ws(sql);
    let first_token: String = stripped
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if !matches!(first_token.to_ascii_uppercase().as_str(), "SELECT" | "WITH") {
        return false;
    }
    !contains_statement_terminator(sql)
}

/// Returns `true` if `sql` contains a `;` that is NOT inside a string literal.
/// Trailing `;` is also rejected — `wrap_with_limit` strips trailing
/// semicolons before formatting, but a caller's `SELECT 1; foo` slips past
/// `trim_end_matches` because of the trailing content. So reject any `;`
/// at all (outside literals).
///
/// String literal recognition: SQL single-quoted strings with `''` escape
/// (standard), plus PostgreSQL-style dollar-quoted strings (`$tag$ ... $tag$`).
/// Conservative — false positives (rejecting weird-but-valid SQL) are
/// acceptable; false negatives (accepting a `;` outside the gate) are not.
fn contains_statement_terminator(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b';' {
            return true;
        }
        if b == b'\'' {
            // Skip a single-quoted string, honoring '' as the literal-quote escape.
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if b == b'$' {
            // Dollar-quoted: scan an optional tag, then look for the
            // matching `$tag$ ... $tag$`. Tags are `[A-Za-z_][A-Za-z0-9_]*`.
            let tag_start = i + 1;
            let mut tag_end = tag_start;
            while tag_end < bytes.len() {
                let c = bytes[tag_end];
                let valid = if tag_end == tag_start {
                    c.is_ascii_alphabetic() || c == b'_'
                } else {
                    c.is_ascii_alphanumeric() || c == b'_'
                };
                if !valid {
                    break;
                }
                tag_end += 1;
            }
            if tag_end < bytes.len() && bytes[tag_end] == b'$' {
                let tag = &bytes[tag_start..tag_end];
                let closing_start = tag_end + 1;
                let mut j = closing_start;
                while j + tag.len() + 1 < bytes.len() {
                    if bytes[j] == b'$'
                        && bytes[j + 1 + tag.len()] == b'$'
                        && &bytes[j + 1..j + 1 + tag.len()] == tag
                    {
                        i = j + 2 + tag.len();
                        break;
                    }
                    j += 1;
                }
                if i <= tag_end {
                    // No matching close — treat the rest as inside the literal.
                    return false;
                }
                continue;
            }
            // Not a dollar-quoted opener — just a bare `$`, fall through.
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            // Line comment — skip to newline.
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            // Block comment — skip to closing delimiter.
            i += 2;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    false
}

fn strip_leading_comments_and_ws(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            // line comment — skip to next newline
            if let Some(nl) = rest.find('\n') {
                s = &rest[nl + 1..];
            } else {
                return "";
            }
        } else if let Some(rest) = s.strip_prefix("/*") {
            // block comment — skip to closing delimiter
            if let Some(end) = rest.find("*/") {
                s = &rest[end + 2..];
            } else {
                return "";
            }
        } else {
            return s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── SELECT gate tests ─────────────────────────────────────────────────

    #[test]
    fn is_read_only_sql_plain_select() {
        assert!(is_read_only_sql("SELECT 1"));
    }

    #[test]
    fn is_read_only_sql_lowercase_select() {
        assert!(is_read_only_sql("select * from t"));
    }

    #[test]
    fn is_read_only_sql_with_clause() {
        assert!(is_read_only_sql("WITH cte AS (SELECT 1) SELECT * FROM cte"));
    }

    #[test]
    fn is_read_only_sql_leading_whitespace() {
        assert!(is_read_only_sql("   \t\n SELECT 1"));
    }

    #[test]
    fn is_read_only_sql_leading_line_comment() {
        assert!(is_read_only_sql("-- get totals\nSELECT count(*) FROM t"));
    }

    #[test]
    fn is_read_only_sql_leading_block_comment() {
        assert!(is_read_only_sql("/* analytics */ SELECT 1"));
    }

    #[test]
    fn is_read_only_sql_mixed_comments_and_ws() {
        assert!(is_read_only_sql(
            "-- line\n/* block */ \n WITH x AS (SELECT 1) SELECT * FROM x"
        ));
    }

    #[test]
    fn is_read_only_sql_rejects_delete() {
        assert!(!is_read_only_sql("DELETE FROM t WHERE id = 1"));
    }

    #[test]
    fn is_read_only_sql_rejects_insert() {
        assert!(!is_read_only_sql("INSERT INTO t VALUES (1)"));
    }

    #[test]
    fn is_read_only_sql_rejects_drop() {
        assert!(!is_read_only_sql("DROP TABLE t"));
    }

    #[test]
    fn is_read_only_sql_rejects_update() {
        assert!(!is_read_only_sql("UPDATE t SET x = 1"));
    }

    #[test]
    fn is_read_only_sql_rejects_multi_statement() {
        // `SELECT 1; DROP TABLE x` passes the first-token check but fails
        // the statement-terminator check. The outer-LIMIT subquery wrap
        // makes the DROP unreachable on warehouses that reject multi-
        // statement subqueries (BigQuery, Snowflake), but DuckDB and
        // ClickHouse have permissive parsers — we reject at the gate so
        // security doesn't depend on per-warehouse quirks.
        assert!(!is_read_only_sql("SELECT 1; DROP TABLE x"));
    }

    #[test]
    fn is_read_only_sql_rejects_trailing_semicolon() {
        // `SELECT 1;` is a single statement but the trailing `;` is rejected
        // to keep the rule simple ("no unquoted `;` at all"). `wrap_with_limit`
        // strips trailing semicolons defensively anyway, so callers don't
        // need to worry about them — but the gate stays strict.
        assert!(!is_read_only_sql("SELECT 1;"));
    }

    #[test]
    fn is_read_only_sql_allows_semicolon_inside_string_literal() {
        // Semicolons inside string literals are not statement terminators —
        // gate must not reject legitimate SQL like `WHERE name = 'a;b'`.
        assert!(is_read_only_sql("SELECT * FROM t WHERE name = 'a;b'"));
    }

    #[test]
    fn is_read_only_sql_allows_escaped_single_quote_in_string() {
        // Standard SQL: '' is the escape for a single quote inside a string
        // literal. `'a''b;c'` is a single string containing `a'b;c` — the `;`
        // is inside the literal and must not trip the terminator check.
        assert!(is_read_only_sql("SELECT * FROM t WHERE name = 'a''b;c'"));
    }

    #[test]
    fn is_read_only_sql_allows_semicolon_inside_dollar_quoted_string() {
        // PostgreSQL dollar-quoted strings: `$tag$ ... $tag$`. Semicolons
        // inside are part of the literal, not statement terminators.
        assert!(is_read_only_sql(
            "SELECT $foo$ has ; semicolons $foo$ AS literal"
        ));
    }

    #[test]
    fn is_read_only_sql_rejects_semicolon_after_string_literal() {
        // A string literal closes; then a real terminator follows.
        assert!(!is_read_only_sql("SELECT 'safe'; DROP TABLE x"));
    }

    #[test]
    fn is_read_only_sql_allows_semicolon_inside_block_comment() {
        // Block comments can contain anything including `;`.
        assert!(is_read_only_sql("SELECT 1 /* harmless ; comment */ FROM t"));
    }

    #[test]
    fn is_read_only_sql_allows_semicolon_inside_line_comment() {
        // Line comments terminate at newline; `;` inside a line comment is
        // not a statement terminator.
        assert!(is_read_only_sql("SELECT 1 -- harmless ; comment\nFROM t"));
    }

    // ── wrap_with_limit tests ─────────────────────────────────────────────

    #[test]
    fn limit_wrap_strips_trailing_semicolon() {
        let wrapped = wrap_with_limit("SELECT 1;", 10000);
        assert!(
            wrapped.contains("SELECT 1\n"),
            "semicolon should be stripped"
        );
        assert!(
            !wrapped.contains("SELECT 1;"),
            "raw semicolon must not appear before closing paren"
        );
    }

    #[test]
    fn limit_wrap_strips_trailing_whitespace_and_semicolon() {
        // "SELECT 1 ;" — space between statement and semicolon
        let wrapped = wrap_with_limit("SELECT 1 ;", 10000);
        assert!(!wrapped.contains(";"), "semicolon must be stripped");
    }

    #[test]
    fn limit_wrap_clean_query_unchanged() {
        let wrapped = wrap_with_limit("SELECT 1", 10000);
        assert!(wrapped.starts_with("SELECT * FROM (\nSELECT 1\n)"));
    }

    #[test]
    fn limit_wrap_applies_max_rows() {
        let wrapped = wrap_with_limit("SELECT 1", 42);
        assert!(wrapped.ends_with("LIMIT 42"));
    }
}
