//! The shape of a SQL text — its first verb and first table — and never its
//! payload: the text can embed literals from user input. What a host-op span
//! and the write audit say about a statement (`db.operation.name`,
//! `db.collection.name`).
//!
//! Beside `url_shape`, its fetch counterpart: the function host and its V8
//! runtime both read a statement by this rule.

use oxy_shared::sql_literal::identifier_like;

/// The first verb and the first table of a SQL text, for `db.operation.name`
/// and `db.collection.name`. Best-effort on a whitespace scan — a CTE reads
/// as `WITH` with no table, which is honest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuerySummary {
    pub verb: String,
    pub table: String,
}

/// `sql` past any leading whitespace, `-- …` line comments and `/* … */` block
/// comments, so the verb is the statement's first keyword rather than `--`. An
/// unterminated block comment leaves nothing.
fn skip_leading_comments(sql: &str) -> &str {
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, next)| next);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, next)| next);
        } else {
            return rest;
        }
        rest = rest.trim_start();
    }
}

/// Replace every single-quoted string literal (`''` escapes included) with a
/// space, so a keyword inside a literal — `select 'x from secret' …` — is
/// never mistaken for the real one. Unterminated literals swallow the rest.
fn strip_string_literals(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            out.push(c);
            continue;
        }
        out.push(' ');
        loop {
            match chars.next() {
                None => return out,
                Some('\'') if chars.peek() == Some(&'\'') => {
                    chars.next();
                }
                Some('\'') => break,
                Some(_) => {}
            }
        }
    }
    out
}

pub fn db_query_summary(sql: &str) -> QuerySummary {
    let sql = strip_string_literals(skip_leading_comments(sql));
    let tokens: Vec<&str> = sql
        .split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ';' || c == ',')
        .filter(|t| !t.is_empty())
        .collect();
    let verb = tokens
        .first()
        .map(|t| t.to_ascii_uppercase())
        .unwrap_or_default();
    let after = |keyword: &str| -> Option<String> {
        tokens
            .iter()
            .position(|t| t.eq_ignore_ascii_case(keyword))
            .and_then(|i| tokens.get(i + 1))
            .map(|t| t.trim_matches(|c| c == '`' || c == '"').to_string())
    };
    let table = match verb.as_str() {
        "SELECT" | "DELETE" => after("FROM"),
        "INSERT" | "REPLACE" => after("INTO"),
        "UPDATE" => tokens.get(1).map(|t| t.to_string()),
        "CREATE" | "DROP" | "ALTER" | "TRUNCATE" => after("TABLE"),
        _ => None,
    }
    .unwrap_or_default();
    let keep = |s: String| {
        if identifier_like(&s) {
            s
        } else {
            String::new()
        }
    };
    QuerySummary {
        verb: keep(verb),
        table: keep(table),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_summary_is_verb_and_table_never_the_text() {
        let s = db_query_summary("select a, b from orders where id = 'secret-42'");
        assert_eq!(s.verb, "SELECT");
        assert_eq!(s.table, "orders");
        assert_eq!(
            db_query_summary("INSERT INTO `ledger` (x) VALUES (1)").table,
            "ledger"
        );
        assert_eq!(
            db_query_summary("update Accounts set x = 1").table,
            "Accounts"
        );
        assert_eq!(db_query_summary("delete from t;").table, "t");
        let cte = db_query_summary("with x as (select 1) select * from x");
        assert_eq!(cte.verb, "WITH");
        assert_eq!(cte.table, "");
        assert_eq!(db_query_summary("").verb, "");
    }

    #[test]
    fn a_leading_comment_is_not_the_verb() {
        // The verb decides whether a write is audited (`is_write_verb`), so a
        // comment-prefixed INSERT read as verb `--` was a write with no row.
        let line = db_query_summary("-- receiving report\nINSERT INTO receipts (a) VALUES (1)");
        assert_eq!(
            (line.verb.as_str(), line.table.as_str()),
            ("INSERT", "receipts")
        );
        let block = db_query_summary("  /* nightly */ /* two */\n update ledger set x = 1");
        assert_eq!(
            (block.verb.as_str(), block.table.as_str()),
            ("UPDATE", "ledger")
        );
        assert_eq!(db_query_summary("-- only a comment").verb, "");
        assert_eq!(db_query_summary("/* unterminated insert into t").verb, "");
    }

    #[test]
    fn a_literal_after_from_is_dropped_not_recorded() {
        // The first FROM is inside a string literal in the select list: with
        // literals stripped first, the real FROM is the one that is read.
        let s = db_query_summary("select 'x from secret-42' , a from t");
        assert_eq!(s.verb, "SELECT");
        assert_eq!(s.table, "t");
        // Whitespace before the closing quote would have made `secret42` an
        // identifier-shaped token; stripping the literal removes the chance.
        assert_eq!(
            db_query_summary("select 'x from secret42 ' , a from t").table,
            "t"
        );
        assert_eq!(
            db_query_summary("select 'it''s from here' from t2").table,
            "t2"
        );
        assert_eq!(db_query_summary("select 'unterminated from x").table, "");
        assert_eq!(strip_string_literals("a 'b''c' d"), "a   d");
        let long = format!("select * from {}", "t".repeat(65));
        assert_eq!(db_query_summary(&long).table, "", "bounded at 64");
        assert_eq!(
            db_query_summary("'x' from t").verb,
            "FROM",
            "the literal contributes nothing; the next token is the verb"
        );
        assert!(identifier_like("orders_v2.$tmp-1"));
        assert!(!identifier_like("secret-42'"));
    }
}
