//! Authoring rules for one `.view.yml` / `.topic.yml`, checked on top of the
//! airlayer shim ([`crate::parse_view_yaml`], [`crate::parse_topic_yaml`]).
//!
//! The shim is deliberately lenient: it defaults a missing `entities:`,
//! `dimensions:` or `views:` and ignores keys it does not know, so a model the
//! engine can run loads. The IDE's single-file detail routes and `oxyc validate`
//! have always held a file to a stricter bar, which `oxy-semantic`'s parser
//! enforced beside its own copy of the model. These are those rules, over the
//! shim's input rather than a second parser:
//!
//! - a file may not use the removed `inherits_from:` / `{{ globals.* }}`
//!   features, which would otherwise be dropped or survive as literal text;
//! - every `{{variables.*}}` reference in a place variables are read must be
//!   well formed;
//! - a view must name `entities` and `dimensions`, a topic its `views`.
//!
//! Use [`parse_view_yaml_checked`] / [`parse_topic_yaml_checked`] where a person
//! is told their file is wrong. The runtime path keeps the lenient parse:
//! tightening it would change what a workspace that runs today means.

use serde_yaml::Value;

use crate::{SemanticError, parse_topic_yaml, parse_view_yaml};

/// The document with every `measures[*].type: avg` rewritten to `average`, or
/// `None` when there is none to rewrite.
pub(crate) fn alias_avg(yaml: &str) -> Option<serde_yaml::Value> {
    let mut doc: serde_yaml::Value = serde_yaml::from_str(yaml).ok()?;
    let mut changed = false;
    for measure in doc.get_mut("measures")?.as_sequence_mut()? {
        if let Some(t) = measure.get_mut("type")
            && t.as_str() == Some("avg")
        {
            *t = serde_yaml::Value::String("average".to_string());
            changed = true;
        }
    }
    changed.then_some(doc)
}

/// What `inherits_from:` / `{{ globals.* }}` leave behind once removed.
fn reject_legacy_globals(content: &str, path: &str) -> Result<(), SemanticError> {
    let has_inherits_from = content
        .lines()
        .any(|line| line.trim_start().starts_with("inherits_from:"));
    let has_globals_template = content.contains("{{globals.") || content.contains("{{ globals.");
    if has_inherits_from || has_globals_template {
        return Err(SemanticError::Authoring(format!(
            "{path} uses removed semantic-model features (`inherits_from:` and/or \
             `{{{{ globals.* }}}}`). The semantics.yml registry has been removed; \
             inline the referenced values directly into the file."
        )));
    }
    Ok(())
}

const VARIABLES: &str = "{{variables";

/// Whether `var_expr` (a `{{variables…}}` span) holds a well-formed
/// `{{variables.<ident>}}`: the identifier starts with a letter or `_` and
/// continues with letters, digits, `_` or `.`.
fn is_well_formed_variable(var_expr: &str) -> bool {
    let mut from = 0;
    while let Some(at) = var_expr[from..].find("{{variables.") {
        let rest = &var_expr[from + at + "{{variables.".len()..];
        let mut chars = rest.char_indices();
        if let Some((_, first)) = chars.next()
            && (first.is_ascii_alphabetic() || first == '_')
        {
            let end = rest
                .char_indices()
                .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '.'))
                .map_or(rest.len(), |(i, _)| i);
            if rest[end..].starts_with("}}") {
                return true;
            }
        }
        from += at + 1;
    }
    false
}

/// The error messages for malformed variable references in `expr`, with
/// `context` naming where it sits.
fn variable_syntax_errors(expr: &str, context: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let mut rest = expr;
    while let Some(at) = rest.find(VARIABLES) {
        let after = &rest[at + VARIABLES.len()..];
        match after.find('}') {
            Some(close) if after[close..].starts_with("}}") => {
                let span_end = at + VARIABLES.len() + close + 2;
                let span = &rest[at..span_end];
                if !is_well_formed_variable(span) {
                    errors.push(format!(
                        "{context} contains invalid variable syntax: '{span}'. Variables must use \
                         format: {{{{variables.name}}}}"
                    ));
                }
                rest = &rest[span_end..];
            }
            _ => rest = after,
        }
    }
    if expr.contains(VARIABLES) && !expr.contains("{{variables.") {
        errors.push(format!(
            "{context} contains incomplete variable expression. Variables must include a name \
             after 'variables.'"
        ));
    }
    errors
}

fn check_text(text: Option<&Value>, context: &str, path: &str) -> Result<(), SemanticError> {
    if let Some(Value::String(s)) = text {
        let errors = variable_syntax_errors(s, &format!("{context} in {path}"));
        if !errors.is_empty() {
            return Err(SemanticError::Authoring(errors.join("; ")));
        }
    }
    Ok(())
}

fn items<'a>(root: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    root.get(key)
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
}

fn check_view_variables(root: &Value, path: &str) -> Result<(), SemanticError> {
    for dimension in items(root, "dimensions") {
        check_text(dimension.get("expr"), "Dimension", path)?;
    }
    for measure in items(root, "measures") {
        check_text(measure.get("expr"), "Measure", path)?;
        for filter in items(measure, "filters") {
            check_text(filter.get("expr"), "Measure filter", path)?;
        }
    }
    check_text(root.get("table"), "Table reference", path)?;
    check_text(root.get("sql"), "SQL query", path)
}

/// Every string anywhere in a topic, with the key path naming it.
fn check_topic_variables(value: &Value, context: &str) -> Result<(), SemanticError> {
    match value {
        Value::String(s) => {
            let errors = variable_syntax_errors(s, context);
            if !errors.is_empty() {
                return Err(SemanticError::Authoring(errors.join("; ")));
            }
        }
        Value::Mapping(map) => {
            for (key, val) in map {
                if let Some(key) = key.as_str() {
                    check_topic_variables(val, &format!("{context}.{key}"))?;
                }
            }
        }
        Value::Sequence(items) => {
            for (i, val) in items.iter().enumerate() {
                check_topic_variables(val, &format!("{context}[{i}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn require_keys(root: &Value, keys: &[&str], what: &str, path: &str) -> Result<(), SemanticError> {
    for key in keys {
        if root.get(*key).is_none() {
            return Err(SemanticError::Authoring(format!(
                "Failed to deserialize {what} from {path}: missing field `{key}`"
            )));
        }
    }
    Ok(())
}

fn parse_value(yaml: &str, path: &str) -> Result<Value, SemanticError> {
    serde_yaml::from_str(yaml).map_err(|e| {
        let at = e
            .location()
            .map(|l| format!(" at line {}, column {}", l.line(), l.column()))
            .unwrap_or_default();
        SemanticError::Authoring(format!("Failed to parse YAML in {path}{at}: {e}"))
    })
}

/// Hold a `.view.yml`'s text to the authoring rules. `path` only names the
/// file in a message.
pub fn check_view_authoring(yaml: &str, path: &str) -> Result<(), SemanticError> {
    reject_legacy_globals(yaml, path)?;
    let root = parse_value(yaml, path)?;
    check_view_variables(&root, path)?;
    require_keys(&root, &["entities", "dimensions"], "view", path)
}

/// Hold a `.topic.yml`'s text to the authoring rules. See
/// [`check_view_authoring`].
pub fn check_topic_authoring(yaml: &str, path: &str) -> Result<(), SemanticError> {
    reject_legacy_globals(yaml, path)?;
    let root = parse_value(yaml, path)?;
    check_topic_variables(&root, &format!("Topic in {path}"))?;
    require_keys(&root, &["views"], "topic", path)
}

/// [`parse_view_yaml`] after [`check_view_authoring`].
pub fn parse_view_yaml_checked(yaml: &str, path: &str) -> Result<airlayer::View, SemanticError> {
    check_view_authoring(yaml, path)?;
    parse_view_yaml(yaml)
}

/// [`parse_topic_yaml`] after [`check_topic_authoring`].
pub fn parse_topic_yaml_checked(yaml: &str, path: &str) -> Result<airlayer::Topic, SemanticError> {
    check_topic_authoring(yaml, path)?;
    parse_topic_yaml(yaml)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str =
        "name: v\nentities: []\ndimensions:\n  - name: id\n    type: number\n    expr: id\n";

    fn err(r: Result<(), SemanticError>) -> String {
        r.expect_err("must be rejected").to_string()
    }

    #[test]
    fn a_complete_view_passes() {
        check_view_authoring(GOOD, "v.view.yml").expect("good view");
    }

    #[test]
    fn legacy_features_are_rejected() {
        let inherits = format!("{GOOD}inherits_from: base\n");
        assert!(
            err(check_view_authoring(&inherits, "v.view.yml")).contains("removed semantic-model")
        );
        let globals = GOOD.replace("expr: id", "expr: \"{{ globals.col }}\"");
        assert!(
            err(check_view_authoring(&globals, "v.view.yml")).contains("removed semantic-model")
        );
    }

    #[test]
    fn missing_required_keys_are_named() {
        let no_entities = "name: v\ndimensions: []\n";
        assert!(
            err(check_view_authoring(no_entities, "v.view.yml"))
                .contains("missing field `entities`")
        );
        let no_dimensions = "name: v\nentities: []\n";
        assert!(
            err(check_view_authoring(no_dimensions, "v.view.yml"))
                .contains("missing field `dimensions`")
        );
        assert!(
            err(check_topic_authoring("name: t\n", "t.topic.yml"))
                .contains("missing field `views`")
        );
    }

    #[test]
    fn variable_syntax_is_checked_where_variables_are_read() {
        for (field, bad) in [
            ("dimension", "{{variables.1bad}}"),
            ("table", "{{variables}}"),
            ("table", "t_{{variables.}}"),
        ] {
            let yaml = match field {
                "dimension" => GOOD.replace("expr: id", &format!("expr: \"{bad}\"")),
                _ => format!("{GOOD}table: \"{bad}\"\n"),
            };
            let message = err(check_view_authoring(&yaml, "v.view.yml"));
            assert!(message.contains("variable"), "{bad}: {message}");
        }
        let ok = GOOD.replace(
            "expr: id",
            "expr: \"{{variables.tenant_id}} + {{variables.a.b}}\"",
        );
        check_view_authoring(&ok, "v.view.yml").expect("well formed");
    }

    #[test]
    fn topic_variables_are_checked_in_every_string() {
        let yaml = "name: t\ndescription: \"{{variables.}}\"\nviews: [a]\n";
        let message = err(check_topic_authoring(yaml, "t.topic.yml"));
        assert!(
            message.contains("Topic in t.topic.yml.description"),
            "{message}"
        );
    }

    #[test]
    fn well_formed_variable_matches_the_old_grammar() {
        assert!(is_well_formed_variable("{{variables.a}}"));
        assert!(is_well_formed_variable("{{variables._a.b9}}"));
        assert!(!is_well_formed_variable("{{variables.}}"));
        assert!(!is_well_formed_variable("{{variables.9a}}"));
        assert!(!is_well_formed_variable("{{variables.a-b}}"));
        assert!(!is_well_formed_variable("{{variables}}"));
    }
}
