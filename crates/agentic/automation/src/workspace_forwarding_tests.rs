//! The blanket `WorkspaceContext` impl forwards every method to its piece.
//!
//! `WorkspaceContext` keeps a default for many methods (for the test fakes
//! that implement it directly). A forwarder missing from the blanket impl in
//! `workspace.rs` would therefore still compile, and a host that implements
//! the three pieces would silently get the trait's default instead of its own
//! override: the preview platform's write hold (`review_sql`, `review_http`,
//! `store_secret`) would fall back to `Proceed`. This test makes that a build
//! failure. It reads the source, so it checks the text the compiler builds.

use std::collections::BTreeSet;

const SRC: &str = include_str!("workspace.rs");

/// The text inside the braces that follow the first match of `starts`, a
/// line prefix, on a line that also contains `contains`. `//` lines dropped.
fn block(src: &str, starts: &str, contains: &str) -> Option<String> {
    let code: Vec<&str> = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    let at = code
        .iter()
        .position(|l| l.starts_with(starts) && l.contains(contains))?;
    let rest = code[at..].join("\n");
    let open = rest.find('{')?;
    let mut depth = 0usize;
    for (i, c) in rest[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(rest[open + 1..open + i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Each `fn name` in `block`, with the text up to the next `fn `.
fn methods(block: &str) -> Vec<(String, String)> {
    block
        .split("fn ")
        .skip(1)
        .filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then(|| (name, rest.to_string()))
        })
        .collect()
}

/// What is wrong with `src`'s blanket impl, empty when nothing is.
fn forwarding_gaps(src: &str) -> Vec<String> {
    let Some(whole) = block(src, "pub trait WorkspaceContext", "WorkspaceContext") else {
        return vec!["`pub trait WorkspaceContext` not found".into()];
    };
    // The real header carries the bounds on the following lines
    // (`impl<T> WorkspaceContext for T` / `where` / `T: … ,`); match the
    // first line only, by its shape, not by the exact bound list.
    let Some(blanket) = block(src, "impl<", "WorkspaceContext for") else {
        return vec!["the blanket `impl<…> WorkspaceContext for …` not found".into()];
    };
    let wanted: BTreeSet<String> = methods(&whole).into_iter().map(|(n, _)| n).collect();
    let forwarded = methods(&blanket);
    let stated: BTreeSet<String> = forwarded.iter().map(|(n, _)| n.clone()).collect();
    let mut gaps = Vec::new();
    for missing in wanted.difference(&stated) {
        gaps.push(format!("`{missing}` is not forwarded"));
    }
    for extra in stated.difference(&wanted) {
        gaps.push(format!(
            "`{extra}` is forwarded but not a WorkspaceContext method"
        ));
    }
    // Forwarded means: calls the piece's method of the same name. A body that
    // restates a default instead would shadow the host's override.
    for (name, body) in &forwarded {
        let calls_piece = ["ConnectorProvider", "SemanticWorkspace", "WorkspaceHost"]
            .iter()
            .any(|piece| body.contains(&format!("{piece}::{name}(self")));
        if !calls_piece {
            gaps.push(format!("`{name}` does not call its piece's `{name}`"));
        }
    }
    gaps
}

#[test]
fn the_blanket_impl_forwards_every_method_to_its_piece() {
    let whole = block(SRC, "pub trait WorkspaceContext", "WorkspaceContext").expect("trait");
    // A floor, so a scan that breaks fails rather than passing on nothing.
    assert!(
        methods(&whole).len() >= 22,
        "WorkspaceContext scan found too few methods"
    );
    let gaps = forwarding_gaps(SRC);
    assert!(gaps.is_empty(), "blanket WorkspaceContext impl: {gaps:#?}");
}

/// The check can fail: drop one forwarder, or restate a default in its place.
#[test]
fn a_missing_or_restated_forwarder_is_caught() {
    let dropped = SRC.replace(
        "    async fn review_sql(&self, database: &str, sql: &str) -> Result<SqlReview, String> {\n        WorkspaceHost::review_sql(self, database, sql).await\n    }\n",
        "",
    );
    assert_ne!(dropped, SRC, "the forwarder this test removes has moved");
    assert!(
        forwarding_gaps(&dropped)
            .iter()
            .any(|g| g.contains("`review_sql` is not forwarded")),
        "{:?}",
        forwarding_gaps(&dropped)
    );

    let restated = SRC.replace(
        "        WorkspaceHost::review_http(self, method, url).await\n",
        "        HttpReview::Proceed\n",
    );
    assert_ne!(restated, SRC, "the forwarder this test rewrites has moved");
    assert!(
        forwarding_gaps(&restated)
            .iter()
            .any(|g| g.contains("`review_http` does not call")),
        "{:?}",
        forwarding_gaps(&restated)
    );
}
