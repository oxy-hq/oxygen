//! Keeps `src/react/` off the FSM, so the FSM can be deleted without editing
//! react.
//!
//! The react runtime is replacing the analytics FSM (`solver/`, most of
//! `tools/`, `pipeline.rs`, `hybrid.rs`, `validation/`, `engine/`, and
//! agentic-core's `orchestrator` / `solver` / `domain` / `state`). What both
//! runtimes need lives in neutral modules (`connectors`, `dates`,
//! `freshness_hint`, `exec`). This test fails if a file under `src/react/`
//! names anything else.
//!
//! **An allow-list, not a deny-list.** Every path into this crate that a react
//! file writes (`crate::…`, `super::…` that climbs to the crate root) must
//! start with a segment in [`CRATE_ALLOWED`]. A deny-list of FSM modules would
//! miss the root re-exports (`crate::AnalyticsSolver`,
//! `crate::build_analytics_handlers`), and react already imports through the
//! root. agentic-core is the other way round: its FSM modules are few and
//! named, so [`CORE_FORBIDDEN`] lists them.
//!
//! **Tokens, not lines.** A grep misses `use crate::{\n    a,\n    solver::X,\n};`.
//! The scan drops comments and string literals, splits the rest into tokens,
//! and expands `{…}` use groups, so a nested multiline import is read as the
//! paths it names.
//!
//! **Tests are scanned too.** A react test that imports the FSM breaks when
//! the FSM goes, the same as react code would.
//!
//! It reads source text and links nothing, like
//! `oxy-airlayer-compat`'s `one_door_guard.rs`.

use std::path::{Path, PathBuf};

/// The first segment a react file may name after `crate::`. Each one is either
/// react itself or neutral ground that both runtimes use and that the FSM
/// delete leaves in place. Only what react names today; add an entry with its
/// reason when react needs another neutral module.
const CRATE_ALLOWED: &[&str] = &[
    // React itself.
    "react",
    // Shared with the FSM, moved out of `solver/` and `tools/` for react.
    "connectors",
    "dates",
    "exec",
    // Shared modules that were never the FSM's.
    "airlayer_compat",
    "anomaly_store",
    "config",
    "events",
    "metric_sink",
    "metric_tree_runner",
    "preagg_exec",
    "semantic",
    // Root re-exports of the modules above.
    "AnalyticsEvent",
    "QuerySource",
    "SemanticCatalog",
];

/// agentic-core's FSM modules. The react loop uses `react`, `tools`, `events`,
/// `result` and the rest; these go with the FSM.
const CORE_FORBIDDEN: &[&str] = &["orchestrator", "solver", "domain", "state"];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    PathSep,
    Open,
    Close,
    Comma,
    Other(char),
}

impl Tok {
    fn punct(c: char) -> Tok {
        match c {
            '{' => Tok::Open,
            '}' => Tok::Close,
            ',' => Tok::Comma,
            other => Tok::Other(other),
        }
    }
}

/// Rust source as tokens, with comments, string literals and char literals
/// dropped (a path named in prose or in a fixture string is not an import).
fn tokenize(src: &str) -> Vec<Tok> {
    let mut lexer = Lexer {
        s: src.chars().collect(),
        i: 0,
        toks: Vec::new(),
    };
    while lexer.i < lexer.s.len() {
        lexer.step();
    }
    lexer.toks
}

struct Lexer {
    s: Vec<char>,
    i: usize,
    toks: Vec<Tok>,
}

impl Lexer {
    fn at(&self, i: usize, pat: &str) -> bool {
        pat.chars()
            .enumerate()
            .all(|(k, c)| self.s.get(i + k) == Some(&c))
    }

    /// Moves past the first `pat` at or after `from`, or to the end.
    fn skip_past(&mut self, from: usize, pat: &str) {
        let n = self.s.len();
        let end = (from..n).find(|&i| self.at(i, pat));
        self.i = end.map_or(n, |e| e + pat.chars().count());
    }

    fn step(&mut self) {
        let c = self.s[self.i];
        if c.is_whitespace() {
            self.i += 1;
        } else if self.at(self.i, "//") {
            self.skip_past(self.i, "\n");
        } else if self.at(self.i, "/*") {
            self.skip_past(self.i + 2, "*/");
        } else if c == '"' {
            self.skip_string();
        } else if c == '\'' {
            self.char_or_lifetime();
        } else if c.is_alphanumeric() || c == '_' {
            self.word();
        } else if self.at(self.i, "::") {
            self.toks.push(Tok::PathSep);
            self.i += 2;
        } else {
            self.toks.push(Tok::punct(c));
            self.i += 1;
        }
    }

    fn skip_string(&mut self) {
        self.i += 1;
        while self.i < self.s.len() && self.s[self.i] != '"' {
            self.i += if self.s[self.i] == '\\' { 2 } else { 1 };
        }
        self.i += 1;
    }

    /// A char literal ('x', '\n', '{') is skipped; a lifetime is not one.
    fn char_or_lifetime(&mut self) {
        if self.s.get(self.i + 1) == Some(&'\\') {
            self.skip_past(self.i + 3, "'");
        } else if self.s.get(self.i + 2) == Some(&'\'') {
            self.i += 3;
        } else {
            self.toks.push(Tok::Other('\''));
            self.i += 1;
        }
    }

    fn word(&mut self) {
        let start = self.i;
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_alphanumeric() || *c == '_')
        {
            self.i += 1;
        }
        let word: String = self.s[start..self.i].iter().collect();
        if (word == "r" || word == "br") && self.raw_string() {
            return;
        }
        self.toks.push(Tok::Ident(word));
    }

    /// Just after an `r` / `br`: skips a raw string (`r"…"`, `r#"…"#`) and
    /// says whether there was one.
    fn raw_string(&mut self) -> bool {
        let hashes = self.s[self.i..].iter().take_while(|c| **c == '#').count();
        let quote = self.i + hashes;
        if self.s.get(quote) != Some(&'"') {
            return false;
        }
        let close = format!("\"{}", "#".repeat(hashes));
        self.skip_past(quote + 1, &close);
        true
    }
}

/// The first segment of each path that starts at `toks[j]`: one for `a::…`,
/// one per element for a `{a, b::{…}, self}` group (`self` is the parent,
/// already checked), `*` for a glob.
fn first_segments(toks: &[Tok], j: usize) -> Vec<String> {
    match toks.get(j) {
        Some(Tok::Ident(name)) => vec![name.clone()],
        Some(Tok::Open) => group_heads(&toks[j..]),
        Some(Tok::Other(c)) => vec![c.to_string()],
        _ => Vec::new(),
    }
}

/// The first token of each element of the `{…}` group `toks` opens with.
fn group_heads(toks: &[Tok]) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut head_next = false;
    for tok in toks {
        if head_next && let Some(head) = element_head(tok) {
            out.push(head);
        }
        head_next = false;
        match tok {
            Tok::Open => {
                depth += 1;
                head_next = depth == 1;
            }
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Tok::Comma => head_next = depth == 1,
            _ => {}
        }
    }
    out
}

fn element_head(tok: &Tok) -> Option<String> {
    match tok {
        Tok::Ident(name) if name != "self" => Some(name.clone()),
        Tok::Other(c) => Some(c.to_string()),
        _ => None,
    }
}

/// The paths in `src` that reach the FSM. `depth` is the file's module depth
/// below the crate root (`react/mod.rs` is 1, `react/run.rs` 2,
/// `react/tools/query.rs` 3): a `super::` chain that long, plus one per
/// enclosing inline `mod x { … }`, lands on the crate root.
fn violations(src: &str, depth: usize) -> Vec<String> {
    let toks = tokenize(src);
    let mut out = Vec::new();
    // One entry per open brace: whether it opened an inline `mod x {`.
    let mut braces: Vec<bool> = Vec::new();
    for (i, tok) in toks.iter().enumerate() {
        match tok {
            Tok::Open => braces.push(opens_inline_mod(&toks, i)),
            Tok::Close => {
                braces.pop();
            }
            Tok::Ident(word) if starts_path(&toks, i) => {
                let inline_mods = braces.iter().filter(|m| **m).count();
                out.extend(check_path(&toks, i, word, depth + inline_mods));
            }
            _ => {}
        }
    }
    out
}

fn opens_inline_mod(toks: &[Tok], i: usize) -> bool {
    i >= 2 && toks[i - 2] == Tok::Ident("mod".into()) && matches!(toks[i - 1], Tok::Ident(_))
}

/// A path's first segment: followed by `::`, and not preceded by one
/// (`foo::crate` is not a root) or by `$` (`$crate` is a macro's).
fn starts_path(toks: &[Tok], i: usize) -> bool {
    let before = i > 0 && matches!(toks[i - 1], Tok::PathSep | Tok::Other('$'));
    !before && toks.get(i + 1) == Some(&Tok::PathSep)
}

/// The violations in the path rooted at `toks[i]` (`word`). `root_depth` is
/// how many `super::` climbs reach the crate root from here.
fn check_path(toks: &[Tok], i: usize, word: &str, root_depth: usize) -> Vec<String> {
    match word {
        "crate" | "agentic_analytics" => not_allowed(word, first_segments(toks, i + 2)),
        "agentic_core" => first_segments(toks, i + 2)
            .into_iter()
            .filter(|seg| CORE_FORBIDDEN.contains(&seg.as_str()))
            .map(|seg| format!("agentic_core::{seg}"))
            .collect(),
        "super" => {
            let climbs = super_climbs(&toks[i..]);
            if climbs < root_depth {
                return Vec::new();
            }
            let prefix = vec!["super"; climbs].join("::");
            not_allowed(&prefix, first_segments(toks, i + 2 * climbs))
        }
        _ => Vec::new(),
    }
}

fn not_allowed(prefix: &str, segments: Vec<String>) -> Vec<String> {
    segments
        .into_iter()
        .filter(|seg| !CRATE_ALLOWED.contains(&seg.as_str()))
        .map(|seg| format!("{prefix}::{seg}"))
        .collect()
}

/// How many `super::` pairs `toks` starts with.
fn super_climbs(toks: &[Tok]) -> usize {
    toks.chunks(2)
        .take_while(|pair| matches!(pair, [Tok::Ident(w), Tok::PathSep] if w == "super"))
        .count()
}

/// Every `.rs` under `src/react/`, as (path below `src/`, module depth, text).
fn react_files() -> Vec<(String, usize, String)> {
    fn walk(dir: &Path, src: &Path, out: &mut Vec<(String, usize, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, src, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let rel = path.strip_prefix(src).unwrap_or(&path);
                let parts = rel.components().count();
                let depth = if rel.ends_with("mod.rs") {
                    parts - 1
                } else {
                    parts
                };
                let text = std::fs::read_to_string(&path).expect("read a react source file");
                let rel = rel.to_string_lossy().replace('\\', "/");
                out.push((rel, depth, text));
            }
        }
    }
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    walk(&src.join("react"), &src, &mut out);
    out
}

#[test]
fn react_names_nothing_of_the_fsm() {
    let files = react_files();
    // A broken walk would pass everything; react has ~30 files.
    assert!(
        files.len() >= 20,
        "the scan saw only {} files under src/react/",
        files.len()
    );
    assert!(
        files
            .iter()
            .any(|(rel, depth, _)| rel == "react/mod.rs" && *depth == 1)
    );
    assert!(
        files
            .iter()
            .any(|(rel, depth, _)| rel == "react/tools/query.rs" && *depth == 3)
    );

    let offenders: Vec<String> = files
        .iter()
        .flat_map(|(rel, depth, text)| {
            violations(text, *depth)
                .into_iter()
                .map(move |v| format!("{rel}: {v}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "src/react/ must not depend on the FSM, so the FSM can be deleted \
         without editing react. Move what both runtimes need into a neutral \
         module (see `connectors`, `dates`, `freshness_hint`, `exec`) and, if \
         it is new, add it to CRATE_ALLOWED with the reason:\n  {}",
        offenders.join("\n  ")
    );
}

#[test]
fn a_multiline_nested_use_group_is_read_as_its_paths() {
    let src = "use crate::{\n    events::AnalyticsEvent,\n    solver::{\n        AnalyticsSolver,\n    },\n};";
    assert_eq!(violations(src, 2), vec!["crate::solver"]);
    assert_eq!(
        violations("use crate::{react::files, tools::{a, b}};", 2),
        vec!["crate::tools"]
    );
}

#[test]
fn a_root_re_export_of_the_fsm_is_caught() {
    assert_eq!(
        violations("let s = crate::AnalyticsSolver::new();", 2),
        vec!["crate::AnalyticsSolver"]
    );
    assert_eq!(violations("use crate::*;", 2), vec!["crate::*"]);
}

#[test]
fn agentic_core_fsm_modules_are_caught() {
    assert_eq!(
        violations(
            "use agentic_core::{events::Event, orchestrator::Orchestrator};",
            2
        ),
        vec!["agentic_core::orchestrator"]
    );
    assert!(violations("use agentic_core::tools::ToolDef;", 2).is_empty());
}

#[test]
fn comments_strings_and_other_crates_do_not_count() {
    let src = r##"
        // use crate::solver::AnalyticsSolver;
        /* crate::tools::x */
        /// [`crate::solver`]
        let a = "crate::solver::x";
        let b = r#"crate::tools"#;
        let c = '{';
        use foo_crate::solver::X;
        use other::crate::solver;
        macro_rules! m { () => { $crate::solver::x } }
        fn f<'a>(x: &'a str) {}
        use crate::react::tools::QueryTool;
    "##;
    assert!(violations(src, 2).is_empty(), "{:?}", violations(src, 2));
}

#[test]
fn super_chains_count_inline_modules() {
    // `react/rollup_tests.rs` (depth 2) inside `mod tests { … }`: two climbs
    // land on `react`, three on the crate root.
    let inside = "mod tests { use super::super::usage_tests::X; }";
    assert!(violations(inside, 2).is_empty());
    let climbs_out = "mod tests { use super::super::super::solver::X; }";
    assert_eq!(
        violations(climbs_out, 2),
        vec!["super::super::super::solver"]
    );
    // `react/tools/x.rs` (depth 3): `super::super::tools` is `crate::react::tools`.
    assert!(violations("use super::super::tools::X;", 3).is_empty());
    assert_eq!(
        violations("use super::super::super::{dates, tools::X};", 3),
        vec!["super::super::super::tools"]
    );
}
