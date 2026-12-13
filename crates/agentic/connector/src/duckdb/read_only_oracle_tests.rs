//! The read-only classifier against an independent reference.
//!
//! `old` re-derives the verdict the scanner gave before it was split into one
//! function per token class, from the same rules but a different structure (a
//! cursor that eats tokens, where the code under test indexes a slice). It was
//! checked against a verbatim copy of the old scanner on every string below
//! before that copy was dropped. The corpus pins today's verdicts by hand; the
//! generated strings pin that nothing else moved. A statement that passes here
//! is allowed onto the shared catalog, so a new verdict that is more
//! permissive than `old` is a leak, not a cleanup.

use super::*;

mod old {
    use crate::connector::{dollar_tag_len, follows_identifier_char, split_sql_statements};

    use super::super::{INSTANCE_FUNCTIONS, READ_FIRST, WRITES};

    /// `true` when every statement in `sql` only reads.
    pub(super) fn is_read_only(sql: &str) -> bool {
        split_sql_statements(sql).iter().all(|s| statement_reads(s))
    }

    fn statement_reads(stmt: &str) -> bool {
        let Some((words, calls)) = scan(stmt) else {
            return false;
        };
        if calls
            .iter()
            .any(|c| INSTANCE_FUNCTIONS.contains(&c.as_str()))
        {
            return false;
        }
        let Some(first) = judged_word(&words) else {
            return true;
        };
        READ_FIRST.contains(&first) && !words.iter().any(|w| WRITES.contains(&w.as_str()))
    }

    /// The word that says what the statement is: the one after `EXPLAIN`
    /// (and its `ANALYZE`), since that is what runs.
    fn judged_word(words: &[String]) -> Option<&str> {
        let mut it = words.iter().map(String::as_str);
        match it.next() {
            Some("EXPLAIN") => match it.next() {
                Some("ANALYZE" | "ANALYSE") => it.next(),
                other => other,
            },
            other => other,
        }
    }

    struct Cursor {
        s: Vec<char>,
        i: usize,
    }

    impl Cursor {
        fn at(&self, k: usize) -> Option<char> {
            self.s.get(self.i + k).copied()
        }

        fn run(&mut self, keep: impl Fn(char) -> bool) -> String {
            let from = self.i;
            while self.at(0).is_some_and(&keep) {
                self.i += 1;
            }
            self.s[from..self.i].iter().collect()
        }

        /// Eats a run quoted by `q`; the text between the quotes, doubled
        /// quotes left as written. `None` when it never closes.
        fn quoted(&mut self) -> Option<String> {
            let q = self.at(0)?;
            let from = self.i + 1;
            self.i = from;
            loop {
                let c = self.at(0)?;
                self.i += 1;
                if c != q {
                    continue;
                }
                if self.at(0) != Some(q) {
                    return Some(self.s[from..self.i - 1].iter().collect());
                }
                self.i += 1;
            }
        }

        fn dollar(&mut self) -> Option<()> {
            if follows_identifier_char(&self.s, self.i) {
                return None;
            }
            let tag: Vec<char> =
                self.s[self.i..self.i + dollar_tag_len(&self.s[self.i..])?].to_vec();
            self.i += tag.len();
            while !self.s[self.i..].starts_with(&tag) {
                if self.i >= self.s.len() {
                    return None;
                }
                self.i += 1;
            }
            self.i += tag.len();
            Some(())
        }

        fn line_comment(&mut self) {
            self.run(|c| c != '\n');
        }

        /// `false` when the comment never closes.
        fn block_comment(&mut self) -> bool {
            self.i += 2;
            while self.i < self.s.len() {
                if self.at(0) == Some('*') && self.at(1) == Some('/') {
                    self.i += 2;
                    return true;
                }
                self.i += 1;
            }
            false
        }

        fn starts_line_comment(&self) -> bool {
            self.at(0) == Some('-') && self.at(1) == Some('-')
        }

        fn starts_block_comment(&self) -> bool {
            self.at(0) == Some('/') && self.at(1) == Some('*')
        }

        /// Whether `(` is the next thing, past spaces and comments. An
        /// unclosed comment counts as one.
        fn call_follows(&self) -> bool {
            let mut peek = Cursor {
                s: self.s.clone(),
                i: self.i,
            };
            loop {
                peek.run(char::is_whitespace);
                if peek.starts_line_comment() {
                    peek.line_comment();
                } else if peek.starts_block_comment() {
                    if !peek.block_comment() {
                        return true;
                    }
                } else {
                    return peek.at(0) == Some('(');
                }
            }
        }
    }

    fn is_name_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || c == '_'
    }

    #[derive(Default)]
    struct Found {
        words: Vec<String>,
        calls: Vec<String>,
    }

    fn scan(stmt: &str) -> Option<(Vec<String>, Vec<String>)> {
        let mut cur = Cursor {
            s: stmt.chars().collect(),
            i: 0,
        };
        let mut found = Found::default();
        while cur.at(0).is_some() {
            step(&mut cur, &mut found)?;
        }
        Some((found.words, found.calls))
    }

    /// Eats one token.
    fn step(cur: &mut Cursor, found: &mut Found) -> Option<()> {
        let c = cur.at(0)?;
        if c == '\'' {
            cur.quoted().map(drop)
        } else if c == '"' || c == '`' {
            quoted_identifier(cur, found, c)
        } else if c == '$' {
            cur.dollar()
        } else if cur.starts_line_comment() {
            Some(cur.line_comment())
        } else if cur.starts_block_comment() {
            cur.block_comment().then_some(())
        } else if c.is_ascii_alphabetic() || c == '_' {
            word(cur, found)
        } else if c.is_ascii_digit() {
            Some(drop(cur.run(is_name_char)))
        } else {
            Some(cur.i += 1)
        }
    }

    fn quoted_identifier(cur: &mut Cursor, found: &mut Found, quote: char) -> Option<()> {
        let inner = cur.quoted()?;
        if cur.call_follows() {
            let doubled = format!("{quote}{quote}");
            let name = inner.replace(&doubled, &quote.to_string());
            found.calls.push(name.to_ascii_uppercase());
        }
        Some(())
    }

    fn word(cur: &mut Cursor, found: &mut Found) -> Option<()> {
        let word = cur.run(is_name_char).to_ascii_uppercase();
        if word == "E" && cur.at(0) == Some('\'') {
            return None;
        }
        if cur.call_follows() {
            found.calls.push(word.clone());
        }
        found.words.push(word);
        Some(())
    }
}

/// Hand-written verdicts, one per token class and write path. `true` is
/// read-only.
const CORPUS: &[(&str, bool)] = &[
    // Plain reads.
    ("SELECT 1", true),
    ("WITH x AS (SELECT 1) SELECT * FROM x", true),
    ("FROM t", true),
    ("VALUES (1)", true),
    ("TABLE t", true),
    ("SHOW TABLES", true),
    ("DESCRIBE t", true),
    ("DESC t", true),
    ("SUMMARIZE t", true),
    ("PIVOT t ON a USING sum(b)", true),
    ("UNPIVOT t ON a", true),
    ("EXPLAIN SELECT 1", true),
    ("EXPLAIN ANALYZE SELECT 1", true),
    ("EXPLAIN ANALYSE SELECT 1", true),
    ("SELECT 1 + 2 * 3 / 4 - 5", true),
    ("SELECT 1e10, 0x1F, 12abc, 1_000", true),
    ("SELECT x.y FROM t", true),
    // Nothing to judge: empty, blank, only comments or literals.
    ("", true),
    ("   ", true),
    ("\n\t", true),
    (";", true),
    ("-- only a comment", true),
    ("/* only a comment */", true),
    ("'SELECT 1'", true),
    ("SELECT 1; -- trailing comment", true),
    // `EXPLAIN` with nothing after it has no first word to judge.
    ("EXPLAIN", true),
    ("EXPLAIN ANALYZE", true),
    // Quotes, comments and dollar quotes hide words and semicolons.
    ("SELECT 'a;b'", true),
    ("SELECT \"a;b\" FROM t", true),
    ("SELECT `a;b` FROM t", true),
    ("SELECT 'a''b; DROP TABLE x'", true),
    ("SELECT \"it\"\"s\" FROM t", true),
    ("SELECT $$a;b$$", true),
    ("SELECT $tag$ ; DROP TABLE x $tag$", true),
    ("SELECT $a$ $b$ DROP $b$ $a$", true),
    ("SELECT 1 -- ; DROP TABLE x", true),
    ("SELECT 1 -- DROP\n, 2", true),
    ("SELECT /* DROP */ 1", true),
    ("SELECT 1 /* a /* DROP */ b */", true),
    ("/* lead */ SELECT 1", true),
    ("-- c\nSELECT 1", true),
    ("SELECT 'DROP' ; SELECT 2", true),
    ("SELECT 'é' AS \"ü\"", true),
    ("SELECT 日本語 FROM t", true),
    ("SELECT \"query\" FROM t", true),
    ("SELECT query FROM t", true),
    // Writes.
    ("INSERT INTO t VALUES (1)", false),
    ("UPDATE t SET a = 1", false),
    ("DELETE FROM t", false),
    (
        "MERGE INTO t USING s ON 1 = 1 WHEN MATCHED THEN DELETE",
        false,
    ),
    ("TRUNCATE t", false),
    ("CREATE TABLE t (a INT)", false),
    ("DROP TABLE t", false),
    ("ALTER TABLE t ADD COLUMN b INT", false),
    ("COPY t TO 'f.csv'", false),
    ("COPY (SELECT 1) TO 'f.csv'", false),
    ("ATTACH 'f.db' AS x", false),
    ("DETACH x", false),
    ("PRAGMA threads = 1", false),
    ("CALL dbgen(sf = 1)", false),
    ("SET threads = 1", false),
    ("INSTALL httpfs", false),
    ("LOAD httpfs", false),
    ("USE other", false),
    ("VACUUM", false),
    ("ANALYZE t", false),
    ("EXPORT DATABASE 'x'", false),
    ("BEGIN", false),
    ("SELECT * INTO t FROM s", false),
    ("WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x", false),
    (
        "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x",
        false,
    ),
    ("EXPLAIN ANALYZE INSERT INTO t VALUES (1)", false),
    ("EXPLAIN INSERT INTO t VALUES (1)", false),
    ("SELECT 1; DROP TABLE t", false),
    ("DROP TABLE t; SELECT 1", false),
    ("SELECT 1; SELECT 2; SELECT 3 INTO t", false),
    (
        "SELECT * FROM read_csv('x'); ALTER TABLE t ADD c INT",
        false,
    ),
    // A write word is still a word next to a comment or a number.
    ("SELECT 1 /* c */ ; DROP/* c */TABLE t", false),
    ("-- c\nDROP TABLE t", false),
    ("SELECT 1\nDROP TABLE t", false),
    // Instance functions, however they are spelled.
    ("SELECT * FROM enable_logging()", false),
    ("SELECT * FROM enable_logging ( )", false),
    ("SELECT * FROM system.enable_logging()", false),
    ("SELECT * FROM main . checkpoint ( )", false),
    ("SELECT * FROM \"query\"('x')", false),
    ("SELECT * FROM \"QUERY\" /* c */ ('x')", false),
    ("SELECT * FROM `checkpoint`()", false),
    ("SELECT * FROM \"a\"\"b\"()", true),
    ("SELECT * FROM enable_logging /* c */ ()", false),
    ("SELECT * FROM enable_logging -- c\n()", false),
    ("SELECT * FROM json_execute_serialized_sql('{}')", false),
    ("SELECT * FROM query('select 1')", false),
    ("SELECT * FROM truncate_duckdb_logs()", false),
    ("SELECT 1; SELECT * FROM force_checkpoint()", false),
    ("SELECT enable_logging FROM t", true),
    ("SELECT 'enable_logging()'", true),
    // What the scanner cannot place is a write.
    ("SELECT 'unclosed", false),
    ("SELECT \"unclosed", false),
    ("SELECT `unclosed", false),
    ("SELECT $$unclosed", false),
    ("SELECT $a$ x $b$", false),
    ("SELECT 1 /* unclosed", false),
    ("SELECT 1 /*", false),
    ("SELECT * FROM enable_logging /* unclosed", false),
    ("SELECT E'x'", false),
    ("select e'x'", false),
    ("SELECT $1", false),
    ("SELECT a$b", false),
    ("SELECT x$y$ FROM t", false),
    ("SELECT$$x$$", false),
    ("SELECT 1; SELECT 'x", false),
];

#[test]
fn corpus_verdicts_are_today_s_verdicts() {
    let wrong: Vec<_> = CORPUS
        .iter()
        .filter(|(sql, want)| is_read_only(sql) != *want)
        .map(|(sql, want)| format!("{sql:?}: want read_only={want}"))
        .collect();
    assert!(wrong.is_empty(), "verdicts moved: {wrong:#?}");
}

#[test]
fn corpus_agrees_with_the_pre_refactor_scanner() {
    let moved: Vec<_> = CORPUS
        .iter()
        .filter(|(sql, _)| is_read_only(sql) != old::is_read_only(sql))
        .collect();
    assert!(moved.is_empty(), "differs from the old scanner: {moved:#?}");
}

/// Pieces of SQL, one or more per token class, that the scanner has to place:
/// quotes, comments, dollar quotes, escape strings, calls, write words.
const FRAGMENTS: &[&str] = &[
    "SELECT",
    " ",
    " ",
    "1",
    "a",
    "'",
    "''",
    "\"",
    "`",
    "$$",
    "$t$",
    "$",
    "$1",
    "--",
    "\n",
    "/*",
    "*/",
    "(",
    ")",
    ";",
    "e",
    "E'",
    "INSERT",
    "DROP",
    "query",
    "enable_logging",
    "x$",
    "_",
    ",",
    "-",
    "/",
    "*",
    "é",
    "\\",
    "INTO",
    "EXPLAIN",
    "ANALYZE",
    "WITH",
    "0x1F",
    "\t",
];

/// A deterministic walk over [`FRAGMENTS`]: no dependency on a generator crate,
/// and the same strings on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % bound
    }
}

fn check_all(strings: impl Iterator<Item = String>) -> (usize, usize) {
    let (mut read, mut write) = (0, 0);
    for sql in strings {
        let got = is_read_only(&sql);
        assert_eq!(got, old::is_read_only(&sql), "verdict moved for {sql:?}");
        if got {
            read += 1;
        } else {
            write += 1;
        }
    }
    (read, write)
}

/// Every string of up to three fragments, bare and after a query head.
#[test]
fn every_short_fragment_string_matches_the_old_scanner() {
    let mut all = Vec::new();
    for a in FRAGMENTS {
        all.push(a.to_string());
        for b in FRAGMENTS {
            all.push(format!("{a}{b}"));
            for c in FRAGMENTS {
                all.push(format!("{a}{b}{c}"));
            }
        }
    }
    let (read, write) = check_all(all.iter().flat_map(|s| {
        [
            s.clone(),
            format!("SELECT 1 {s}"),
            format!("WITH x AS (SELECT 1) SELECT * FROM x {s}"),
        ]
    }));
    // The walk must reach both verdicts, or it proves nothing.
    assert!(read > 1_000 && write > 1_000, "read {read}, write {write}");
}

/// Longer strings, drawn at random from the same fragments.
#[test]
fn long_random_fragment_strings_match_the_old_scanner() {
    let mut rng = Lcg(0x5eed_cafe);
    let strings = (0..150_000).map(|_| {
        let len = 4 + rng.next(8);
        let body: String = (0..len)
            .map(|_| FRAGMENTS[rng.next(FRAGMENTS.len())])
            .collect();
        match rng.next(3) {
            0 => body,
            1 => format!("SELECT 1 {body}"),
            _ => format!("SELECT {body}"),
        }
    });
    let (read, write) = check_all(strings);
    assert!(read > 100 && write > 100, "read {read}, write {write}");
}
