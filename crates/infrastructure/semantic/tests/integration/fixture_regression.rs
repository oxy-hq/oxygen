//! Every `.view.yml` / `.topic.yml` in the repository, through the one parser.
//!
//! This is the half of the old `oxy-semantic` differential (that parser read
//! the same 249 files beside this one, and the two agreed on every field a
//! consumer reads) that outlived the old parser. It pins which fixtures the
//! authoring check refuses, and that the lenient runtime parse still accepts
//! all but the two that are not YAML a view can be read from.

use std::path::{Path, PathBuf};

use oxy_airlayer_compat::{
    parse_topic_yaml, parse_topic_yaml_checked, parse_view_yaml, parse_view_yaml_checked,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | "dist")
            {
                continue;
            }
            walk(&p, out);
        } else if [".view.yml", ".view.yaml", ".topic.yml", ".topic.yaml"]
            .iter()
            .any(|s| name.ends_with(s))
        {
            out.push(p);
        }
    }
}

/// Fixtures the authoring check refuses, and why. The old parser refused
/// exactly these and no others.
const REFUSED: &[&str] = &[
    // a variable reference that is not `{{variables.<name>}}`
    "sdk/cli/fixtures/validate-parity/cases/topic-bad-variable/semantics/topics/t.topic.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-bad-variable/semantics/views/v.view.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-incomplete-variable/semantics/views/v.view.yml",
    // the removed `inherits_from:` / `{{ globals.* }}` features
    "sdk/cli/fixtures/validate-parity/cases/view-legacy-globals/semantics/views/v.view.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-legacy-inherits/semantics/views/v.view.yml",
    // a required key the lenient parse defaults
    "sdk/cli/fixtures/validate-parity/cases/topic-missing-views/semantics/topics/t.topic.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-missing-entities/semantics/views/v.view.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-outside-semantics/models/v.view.yml",
    "tests/fixtures/semantic-variables/views/test_sales.view.yml",
    "tests/fixtures/semantic-variables/views/test_users.view.yml",
    // not parseable at all
    "sdk/cli/fixtures/validate-parity/cases/view-bad-measure-type/semantics/views/v.view.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-yaml-syntax/semantics/views/v.view.yml",
];

/// The two of those the lenient parse refuses too.
const UNPARSEABLE: &[&str] = &[
    "sdk/cli/fixtures/validate-parity/cases/view-bad-measure-type/semantics/views/v.view.yml",
    "sdk/cli/fixtures/validate-parity/cases/view-yaml-syntax/semantics/views/v.view.yml",
];

#[test]
fn the_authoring_check_refuses_exactly_the_pinned_fixtures() {
    let root = root();
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(files.len() > 200, "fixtures were found: {}", files.len());

    let (mut refused, mut lenient_refused) = (Vec::new(), Vec::new());
    for f in &files {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let text = std::fs::read_to_string(f).unwrap();
        let is_view = f.file_name().unwrap().to_string_lossy().contains(".view.");
        let (checked, lenient) = if is_view {
            (
                parse_view_yaml_checked(&text, &rel).is_ok(),
                parse_view_yaml(&text).is_ok(),
            )
        } else {
            (
                parse_topic_yaml_checked(&text, &rel).is_ok(),
                parse_topic_yaml(&text).is_ok(),
            )
        };
        if !checked {
            refused.push(rel.clone());
        }
        if !lenient {
            lenient_refused.push(rel);
        }
    }
    refused.sort();
    lenient_refused.sort();
    let mut want: Vec<String> = REFUSED.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(refused, want, "the authoring check's verdicts moved");
    let mut want: Vec<String> = UNPARSEABLE.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(lenient_refused, want, "the lenient parse's verdicts moved");
}

/// `type: avg` is accepted by every surface, as `oxyc validate` has always
/// told people it is.
#[test]
fn the_avg_alias_parses_to_average() {
    let yaml = "name: v\nentities: []\ndimensions: []\nmeasures:\n  - name: m\n    type: avg\n    expr: x\n";
    let view = parse_view_yaml_checked(yaml, "v.view.yml").expect("avg is accepted");
    let measure = &view.measures.expect("measures")[0];
    assert_eq!(
        serde_json::to_value(&measure.measure_type).unwrap(),
        "average"
    );
}
