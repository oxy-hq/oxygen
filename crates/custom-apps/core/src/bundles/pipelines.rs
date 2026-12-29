//! The manifest's `pipelines` block and the functions it names, as publish
//! checks them (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §3.2, §4.1).
//!
//! The block's own shape, names, limits and keys are checked by
//! `agentic_core::pipeline_manifest::check_pipelines`. Here, the checks that
//! read the app's functions too:
//!
//! - a pipeline's `source` names a function the manifest declares, and that
//!   function says `"pipelineSource": true`;
//! - a `pipelineSource` function is started by nothing but its pipeline's
//!   page executor: it declares no `schedule`, `webhook`, `on`, `mail`,
//!   `task`, `callable` or `check`, and no `route: true` (a source function
//!   is never served over HTTP; `FunctionManifestEntry::served_over_http`);
//! - no function's `on: { table }` names an `_aw_*` table: the page ledger and
//!   the fences are not app tables, and a fence changes on every page;
//! - no function's `on: { table }` names a `replace` resource's table or one
//!   of its children (phase 2d). A `replace` run swaps a new table in at its
//!   end (`DROP` the old, `RENAME` the stage), so the table's DuckLake id
//!   changes on every run, and the table watch reads an id change as a
//!   broken watch (`table_watch::track`). Watch a view over it instead, or
//!   use another disposition.
//!
//! And, against the bundle's `airhouseMigrations` ([`check_migration_overlap`],
//! design §4.2): a pipeline's tables are inferred and owned by the pipeline,
//! so no migration may create, alter, rename to or drop a table a resource
//! names or one its normalizer could make (`<resource>__*`), nor take such a
//! name for a view. A migration may create a view over one.
//!
//! The first problem refuses the publish, naming the pipeline or the function
//! and the field.

use std::collections::BTreeSet;

use agentic_core::pipeline_manifest::{check_pipelines as check_block, parse_pipelines};
use serde_json::Value;

use crate::app_migrations::types::DeclaredMigration;
use crate::bundle_validation::BundleValidation;

/// The keys that start a function some other way than its pipeline. A
/// `pipelineSource` function declares none of them.
const OTHER_DOORS: [&str; 7] = [
    "schedule", "webhook", "on", "mail", "task", "callable", "check",
];

/// Whether a function's manifest entry says `"pipelineSource": true`.
pub fn is_pipeline_source(spec: &Value) -> bool {
    spec.get("pipelineSource").and_then(Value::as_bool) == Some(true)
}

/// Check the manifest's `pipelines` against itself and the app's functions
/// (`specs`: each declared function's name and manifest entry).
pub fn check(manifest: Option<&Value>, specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    let block = manifest.and_then(|m| m.get("pipelines"));
    let pipelines = parse_pipelines(block).map_err(problem)?;
    check_block(&pipelines).map_err(problem)?;
    let sources: BTreeSet<&str> = specs
        .iter()
        .filter(|(_, spec)| is_pipeline_source(spec))
        .map(|(name, _)| name.as_str())
        .collect();
    for (name, spec) in &pipelines {
        let Some(function) = spec.source_function() else {
            continue;
        };
        if !specs.iter().any(|(f, _)| f == function) {
            return Err(BundleValidation::new(
                "pipeline_source_missing",
                format!(
                    "Pipeline {name:?} names source function {function:?}, which the manifest does not declare."
                ),
                format!(
                    "Declare functions.{function} with \"pipelineSource\": true, or fix pipelines.{name}.source."
                ),
            ));
        }
        if !sources.contains(function) {
            return Err(BundleValidation::new(
                "pipeline_source_not_marked",
                format!(
                    "Pipeline {name:?} names function {function:?}, which does not say \
                     \"pipelineSource\": true."
                ),
                format!("Add \"pipelineSource\": true to functions.{function}."),
            ));
        }
    }
    let replace = replace_resources(&pipelines);
    for (name, spec) in specs {
        if is_pipeline_source(spec) {
            check_source_function(name, spec)?;
        }
        check_no_aw_watch(name, spec)?;
        check_no_replace_watch(name, spec, &replace)?;
    }
    Ok(())
}

/// Every `replace` resource's name, lowercased, across the pipelines.
fn replace_resources(
    pipelines: &std::collections::BTreeMap<String, agentic_core::pipeline_manifest::PipelineSpec>,
) -> Vec<String> {
    use agentic_core::pipeline_manifest::Disposition;
    pipelines
        .values()
        .flat_map(|p| p.resources.iter())
        .filter(|(_, r)| r.disposition == Disposition::Replace)
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect()
}

/// Whether `table` is `resource`'s root or a child its normalizer could make
/// (`<resource>__*`), case-insensitively.
fn owned_by(table: &str, resource: &str) -> bool {
    let t = table.to_ascii_lowercase();
    let r = resource.to_ascii_lowercase();
    t == r
        || t.strip_prefix(&r)
            .is_some_and(|rest| rest.starts_with("__"))
}

fn check_no_replace_watch(
    name: &str,
    spec: &Value,
    replace: &[String],
) -> Result<(), BundleValidation> {
    let hit = watched_tables(spec)
        .into_iter()
        .find_map(|t| replace.iter().find(|r| owned_by(&t, r)).map(|r| (t, r)));
    if let Some((table, resource)) = hit {
        return Err(BundleValidation::new(
            "pipeline_replace_table_watched",
            format!(
                "Function {name:?} watches {table:?}, a table of the replace resource \
                 {resource:?}. A replace run swaps a new table in at its end, so the table \
                 changes identity every run and the watch would break."
            ),
            format!(
                "Watch a view over the table instead, or give {resource:?} another disposition."
            ),
        ));
    }
    Ok(())
}

/// What a migration statement does to which relations: each name it
/// creates, alters, renames to or drops, with the verb.
fn table_targets(statement: &str) -> Vec<(&'static str, String)> {
    let words: Vec<&str> = statement.split_whitespace().collect();
    let upper: Vec<String> = words.iter().map(|w| w.to_ascii_uppercase()).collect();
    let at = |i: usize| upper.get(i).map(String::as_str);
    let mut i = 1;
    while matches!(at(i), Some("OR" | "REPLACE" | "TEMP" | "TEMPORARY")) {
        i += 1;
    }
    let verb = match (at(0), at(i)) {
        (Some("CREATE"), Some("TABLE")) => "creates table",
        (Some("CREATE"), Some("VIEW")) => "creates a view named",
        (Some("ALTER"), Some("TABLE")) => "alters table",
        (Some("DROP"), Some("TABLE" | "VIEW")) => "drops",
        _ => return Vec::new(),
    };
    i += 1;
    while matches!(at(i), Some("IF" | "NOT" | "EXISTS" | "ONLY")) {
        i += 1;
    }
    let mut names = vec![];
    if verb == "drops" {
        // DROP TABLE a, b, c
        for w in &words[i.min(words.len())..] {
            names.extend(w.split(',').filter(|n| !n.is_empty()).map(relation));
        }
    } else if let Some(w) = words.get(i) {
        names.push(relation(w));
    }
    // ALTER TABLE x RENAME TO y: y is written too.
    if verb == "alters table"
        && let Some(to) = upper
            .windows(2)
            .position(|w| w[0] == "RENAME" && w[1] == "TO")
        && let Some(w) = words.get(to + 2)
    {
        names.push(relation(w));
    }
    names.into_iter().map(|n| (verb, n)).collect()
}

/// A relation's own name from a token: no schema, quotes, column list or
/// trailing punctuation.
fn relation(token: &str) -> String {
    let name = token.split(['(', ',', ';']).next().unwrap_or(token);
    name.rsplit('.')
        .next()
        .unwrap_or(name)
        .trim_matches('"')
        .to_string()
}

/// Refuse an `airhouseMigrations` file that creates, alters or drops a table
/// a pipeline resource owns (module docs). `app_slug` names the schema the
/// files were checked against, so each file is read as the promote runs it.
pub fn check_migration_overlap(
    manifest: Option<&Value>,
    migrations: &[DeclaredMigration],
    app_slug: &str,
) -> Result<(), BundleValidation> {
    if migrations.is_empty() {
        return Ok(());
    }
    let block = manifest.and_then(|m| m.get("pipelines"));
    let pipelines = parse_pipelines(block).map_err(problem)?;
    let resources: Vec<(&str, &str)> = pipelines
        .iter()
        .flat_map(|(p, spec)| spec.resources.keys().map(move |r| (p.as_str(), r.as_str())))
        .collect();
    if resources.is_empty() {
        return Ok(());
    }
    let Ok(schema) = crate::app_migrations::airhouse_rules::airhouse_schema_for(app_slug) else {
        return Ok(());
    };
    for m in migrations {
        let Ok(statements) = crate::app_migrations::airhouse_rules::check_file(m, &schema) else {
            continue;
        };
        for (verb, table) in statements.iter().flat_map(|st| table_targets(st)) {
            if let Some((pipeline, resource)) = resources.iter().find(|(_, r)| owned_by(&table, r))
            {
                return Err(BundleValidation::new(
                    "pipeline_table_in_migration",
                    format!(
                        "airhouseMigrations file {:?} {verb} {table:?}, which resource \
                         {resource:?} of pipeline {pipeline:?} owns. A pipeline creates and \
                         widens its own tables.",
                        m.filename
                    ),
                    "Remove the statement, rename the table, or make it a view over the \
                     pipeline's table (CREATE VIEW).",
                ));
            }
        }
    }
    Ok(())
}

fn problem(p: agentic_core::pipeline_manifest::PipelineProblem) -> BundleValidation {
    BundleValidation::new(p.code, p.message, p.fix)
}

/// A key that is present and not `null` or `false`.
fn declares(spec: &Value, key: &str) -> bool {
    !matches!(spec.get(key), None | Some(Value::Null | Value::Bool(false)))
}

fn check_source_function(name: &str, spec: &Value) -> Result<(), BundleValidation> {
    if let Some(key) = OTHER_DOORS.into_iter().find(|k| declares(spec, k)) {
        return Err(BundleValidation::new(
            "pipeline_source_other_trigger",
            format!(
                "Function {name:?} is a pipeline source and also declares `{key}`. A source is \
                 started only by its pipeline, which loads what it returns and moves the cursor; \
                 started any other way, a page would be pulled and dropped."
            ),
            format!("Remove functions.{name}.{key}, or move that work to another function."),
        ));
    }
    if spec.get("route").and_then(Value::as_bool) == Some(true) {
        return Err(BundleValidation::new(
            "pipeline_source_other_trigger",
            format!(
                "Function {name:?} is a pipeline source and says `route: true`. A source is \
                 never served over HTTP."
            ),
            format!("Remove functions.{name}.route."),
        ));
    }
    Ok(())
}

/// The table names an `on` watches: each `{ "table": "<db>:<schema>.<table>" }`
/// entry's last segment.
fn watched_tables(spec: &Value) -> Vec<String> {
    let entries: Vec<&Value> = match spec.get("on") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter_map(|e| e.get("table").and_then(Value::as_str))
        .map(|t| t.rsplit(['.', ':']).next().unwrap_or(t).to_string())
        .collect()
}

fn check_no_aw_watch(name: &str, spec: &Value) -> Result<(), BundleValidation> {
    if let Some(table) = watched_tables(spec)
        .into_iter()
        .find(|t| t.starts_with("_aw_"))
    {
        return Err(BundleValidation::new(
            "pipeline_internal_table_watched",
            format!(
                "Function {name:?} watches {table:?}. `_aw_*` tables are a pipeline's ledger and \
                 fences, not app tables, and a fence changes on every page."
            ),
            format!("Watch the pipeline's own tables in functions.{name}.on instead."),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "pipelines_tests.rs"]
mod tests;
