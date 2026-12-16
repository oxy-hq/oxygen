use super::*;

/// The text as the report shows it, for a statement with no `queryid`.
fn sanitize(raw: &str) -> String {
    sanitize_query(raw, None)
}

#[test]
fn a_quoted_literal_never_reaches_the_report() {
    assert_eq!(
        sanitize("SELECT * FROM users WHERE email = 'a@b.c' AND id = $1"),
        "SELECT * FROM users WHERE email = '?' AND id = $1"
    );
    // A doubled quote is an escaped one, not the end of the string.
    assert_eq!(
        sanitize("COMMENT ON TABLE t IS 'it''s private, ok'"),
        "COMMENT ON TABLE t IS '?'"
    );
    // The read cuts the text at 2000 characters, which can leave a string open:
    // everything after its opening quote is masked.
    assert_eq!(sanitize("SET x = 'private and more"), "SET x = '?'");
    // A normalised statement is unchanged.
    assert_eq!(
        sanitize("UPDATE t SET a = $1 WHERE id = $2"),
        "UPDATE t SET a = $1 WHERE id = $2"
    );
}

#[test]
fn a_dollar_quoted_body_is_masked_to_its_matching_tag() {
    assert_eq!(
        sanitize("DO $$BEGIN PERFORM 'hunter2'; END$$ ; SELECT $1"),
        "DO '?' ; SELECT $1"
    );
    // A tagged quote ends only at the same tag; `$$` inside it is body.
    assert_eq!(
        sanitize("SELECT $x$a $$ b hunter2$x$, $y$c$y$"),
        "SELECT '?', '?'"
    );
    // Parameters, and `$` inside an identifier, are not quotes.
    assert_eq!(
        sanitize("SELECT a$b FROM t WHERE x = $1 AND y = $2"),
        "SELECT a$b FROM t WHERE x = $1 AND y = $2"
    );
    // Open at the cut: masked to the end.
    assert_eq!(sanitize("DO $f$ hunter2"), "DO '?'");
}

#[test]
fn an_escape_string_ends_at_its_unescaped_quote() {
    assert_eq!(sanitize(r"SELECT E'a\'b' AS x"), "SELECT '?' AS x");
    assert_eq!(sanitize(r"SELECT e'ab\\', 'cd'"), "SELECT '?', '?'");
    // A word ending in `e` before a quote is not an escape prefix.
    assert_eq!(
        sanitize(r"SELECT 1 WHERE note='a\' OR 1=1"),
        "SELECT 1 WHERE note='?' OR 1=1"
    );
}

#[test]
fn comments_are_dropped_and_identifiers_kept_whole() {
    assert_eq!(
        sanitize("SELECT a -- it's here\nFROM t WHERE b = 'hunter2'"),
        "SELECT a FROM t WHERE b = '?'"
    );
    assert_eq!(
        sanitize("SELECT /* don't /* nested ' */ */ a FROM t WHERE b = 'x'"),
        "SELECT a FROM t WHERE b = '?'"
    );
    // A quote inside an identifier opens nothing.
    assert_eq!(
        sanitize(r#"SELECT "o'brien" FROM t WHERE b = 'hunter2'"#),
        r#"SELECT "o'brien" FROM t WHERE b = '?'"#
    );
}

#[test]
fn a_utility_statement_naming_a_credential_is_redacted_with_its_queryid() {
    for raw in [
        "ALTER ROLE app PASSWORD 'hunter2'",
        "alter role app with encrypted password $$hunter2$$",
        "CREATE USER MAPPING FOR app SERVER s OPTIONS (password 'x')",
        "/* migrate */ ALTER SYSTEM SET some.secret = 'x'",
        "SET my.token = 'x'",
    ] {
        assert_eq!(sanitize(raw), REDACTED, "{raw}");
    }
    assert_eq!(
        sanitize_query("ALTER ROLE x PASSWORD $$y$$", Some(1234)),
        "<statement redacted: may hold a credential> (queryid 1234)"
    );
    // A whole word only: a column that merely contains one is not redacted.
    assert_eq!(
        sanitize("ALTER TABLE users ADD COLUMN password_hash text"),
        "ALTER TABLE users ADD COLUMN password_hash text"
    );
}

/// The view normalises DML, so a read or write of a `token` or `secret` column
/// carries `$n`, not a value, and must stay readable: those are statements the
/// report exists to name.
#[test]
fn dml_naming_a_credential_column_stays_readable() {
    for raw in [
        "UPDATE tokens SET token = $1",
        r#"SELECT "device_tokens"."token" FROM "device_tokens" WHERE "device_tokens"."id" = $1"#,
        "WITH k AS (SELECT secret FROM server_keys) SELECT * FROM k",
        "(SELECT token FROM org_invitations WHERE id = $1)",
    ] {
        assert_eq!(sanitize_query(raw, Some(7)), raw, "{raw}");
    }
    // A leading comment does not hide the keyword, and literals are still masked.
    assert_eq!(
        sanitize("-- password reset\n/* app */ DELETE FROM org_invitations WHERE token = 'abc'"),
        "DELETE FROM org_invitations WHERE token = '?'"
    );
}

#[test]
fn whitespace_folds_and_long_text_is_cut_on_a_character() {
    assert_eq!(
        sanitize("  SELECT a,\n\t  b\n FROM t \n"),
        "SELECT a, b FROM t"
    );
    let long = format!("SELECT {}", "é".repeat(QUERY_CHARS * 2));
    let cut = sanitize(&long);
    assert!(cut.ends_with('…'), "{cut}");
    assert_eq!(cut.chars().count(), QUERY_CHARS + 1);
    let exact = "x".repeat(QUERY_CHARS);
    assert_eq!(sanitize(&exact), exact, "a text at the limit is not cut");
}
