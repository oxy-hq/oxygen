//! The blanket `ProjectContext` impl forwards every method to its piece.
//!
//! `ProjectContext` keeps a default for most methods (for the test fakes that
//! implement it directly). A forwarder missing from the blanket impl in
//! `agentic_runtime::platform::project_context` would therefore still compile, and a host that implements the four
//! pieces (depth E6) would silently get the trait's default instead of its own
//! override: a held request would stop reporting `is_workspace_preview`, and
//! the pipeline would build it an automation runner. This test makes that a
//! build failure. It reads the source, so it checks the text the compiler
//! builds. The same check as automation's `workspace_forwarding_tests`.

use std::collections::BTreeSet;

/// The trait and its blanket impl, in `agentic-runtime` since domain R5 (in
/// `agentic-ports` from depth agentic-4 A1). The check stays here, beside the
/// fakes and hosts it protects.
const SRC: &str = include_str!("../../../runtime/src/platform/project_context.rs");

/// The pieces, and the one method whose piece method has another name: the
/// revision rebuild, which hands back the host's own type.
const PIECES: [&str; 4] = [
    "ProjectConnectors",
    "ModelResolver",
    "MetricWorkspace",
    "ProjectHost",
];
const RENAMED: [(&str, &str); 1] = [(
    "at_current_promoted_revision",
    "rebuilt_at_current_revision",
)];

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
    let Some(whole) = block(src, "pub trait ProjectContext", "ProjectContext") else {
        return vec!["`pub trait ProjectContext` not found".into()];
    };
    let Some(blanket) = block(src, "impl<", "ProjectContext for") else {
        return vec!["the blanket `impl<…> ProjectContext for …` not found".into()];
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
            "`{extra}` is forwarded but not a ProjectContext method"
        ));
    }
    // Forwarded means: calls a piece's method of the same name (or its renamed
    // one). A body that restates a default instead would shadow the host's
    // override.
    for (name, body) in &forwarded {
        let target = RENAMED
            .iter()
            .find(|(from, _)| from == name)
            .map_or(name.as_str(), |(_, to)| to);
        let calls_piece = PIECES
            .iter()
            .any(|piece| body.contains(&format!("{piece}::{target}(self")));
        if !calls_piece {
            gaps.push(format!("`{name}` does not call its piece's `{target}`"));
        }
    }
    gaps
}

#[test]
fn the_blanket_impl_forwards_every_method_to_its_piece() {
    let whole = block(SRC, "pub trait ProjectContext", "ProjectContext").expect("trait");
    // A floor, so a scan that breaks fails rather than passing on nothing.
    assert!(
        methods(&whole).len() >= 26,
        "ProjectContext scan found too few methods"
    );
    let gaps = forwarding_gaps(SRC);
    assert!(gaps.is_empty(), "blanket ProjectContext impl: {gaps:#?}");
}

/// The check can fail: drop one forwarder, or restate a default in its place.
#[test]
fn a_missing_or_restated_forwarder_is_caught() {
    let dropped = SRC.replace(
        "    fn staging_app_id(&self) -> Option<uuid::Uuid> {\n        ProjectHost::staging_app_id(self)\n    }\n",
        "",
    );
    assert_ne!(dropped, SRC, "the forwarder this test removes has moved");
    assert!(
        forwarding_gaps(&dropped)
            .iter()
            .any(|g| g.contains("`staging_app_id` is not forwarded")),
        "{:?}",
        forwarding_gaps(&dropped)
    );

    let restated = SRC.replace(
        "        ProjectHost::is_workspace_preview(self)\n",
        "        false\n",
    );
    assert_ne!(restated, SRC, "the forwarder this test rewrites has moved");
    assert!(
        forwarding_gaps(&restated)
            .iter()
            .any(|g| g.contains("`is_workspace_preview` does not call")),
        "{:?}",
        forwarding_gaps(&restated)
    );
}
