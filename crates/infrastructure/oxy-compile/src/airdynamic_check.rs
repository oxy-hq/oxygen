//! A `*.dynamic.yml` world compiles to one `airdynamic_definitions` row, or to a problem.
//!
//! Compile runs the wire's `parse_world` (the same parse and shape check the engine runs on
//! load) and refuses a `scoring.schedule` that `croner` will not read as a 5-field cron, or a
//! stage `grain.timezone` that is not an IANA zone. The row keeps the file as authored; what
//! the engine needs beyond it is the `schema_hash`.

use std::str::FromStr;

use oxy_airdynamic_wire::world::{StageDef, WorldDef, parse_world, schema_hash};

use std::sync::Arc;

use crate::compile::{CompiledAirdynamicWorld, CompiledRow, ConfigGate};
use crate::manifest::SourceEntry;
use crate::outcome::{FailureKind, FileFailure};
use crate::semantic_gate::{SemanticNames, as_sources};
use crate::walker::DiscoveredFile;

pub(crate) fn compile_world(
    file: &DiscoveredFile,
    content: &str,
) -> Result<Vec<CompiledRow>, FileFailure> {
    let refuse = |message: String| FileFailure {
        path: file.rel_path.clone(),
        kind: FailureKind::Validation,
        message,
    };
    let def = parse_world(content).map_err(|e| refuse(e.to_string()))?;
    let schedule = def.scoring.schedule.clone();
    // croner also reads 6-field (seconds) expressions; a world's schedule is 5-field only.
    if schedule.split_whitespace().count() != 5 {
        return Err(refuse(format!(
            "scoring.schedule {schedule:?} is not a 5-field cron expression"
        )));
    }
    croner::Cron::from_str(&schedule).map_err(|e| {
        refuse(format!(
            "scoring.schedule {schedule:?} is not a 5-field cron expression: {e}"
        ))
    })?;
    check_timezones(&def).map_err(refuse)?;
    Ok(vec![CompiledRow::AirdynamicWorld(
        CompiledAirdynamicWorld {
            world: def.name.clone(),
            file_path: file.rel_path.clone(),
            source: content.to_string(),
            schema_hash: schema_hash(&def),
            schedule: Some(schedule),
            // The first stage's timezone (the plan defines it that way).
            timezone: def.stages.first().and_then(|s| s.grain.timezone.clone()),
        },
    )])
}

/// Every stage's `grain.timezone` names an IANA zone. One the scheduler and the scorer cannot
/// read would compile, then never schedule or score, and nothing would say why.
fn check_timezones(def: &WorldDef) -> Result<(), String> {
    for (i, stage) in def.stages.iter().enumerate() {
        if let Some(tz) = &stage.grain.timezone
            && chrono_tz::Tz::from_str(tz).is_err()
        {
            return Err(format!(
                "stages[{i}].grain.timezone {tz:?} is not an IANA time zone"
            ));
        }
    }
    Ok(())
}

/// Asks `gate` for the revision's semantic names (only when a world needs them), then
/// [`resolve`]s every world against them. Runs after `semantic_gate::judge`.
pub(crate) async fn resolve_worlds(
    gate: Option<&Arc<dyn ConfigGate>>,
    rows: &mut Vec<CompiledRow>,
    sources: &[SourceEntry],
    problems: &mut Vec<FileFailure>,
) {
    if !rows
        .iter()
        .any(|r| matches!(r, CompiledRow::AirdynamicWorld(_)))
    {
        return;
    }
    let names = match gate.cloned() {
        None => Ok(None),
        Some(gate) => {
            let config = rows.iter().find_map(|row| match row {
                CompiledRow::Config(cfg) => Some((**cfg).clone()),
                _ => None,
            });
            let of_kind = |kind: &str| -> Vec<(String, String)> {
                sources
                    .iter()
                    .filter(|e| e.kind == kind)
                    .filter_map(|e| Some((e.file_path.clone(), e.text.clone()?)))
                    .collect()
            };
            let (views, topics) = (of_kind("view"), of_kind("topic"));
            tokio::task::spawn_blocking(move || {
                gate.semantic_names(config.as_ref(), &as_sources(&views), &as_sources(&topics))
            })
            .await
        }
    };
    match names {
        Ok(names) => resolve(rows, names.as_ref(), problems),
        Err(e) => {
            tracing::error!(error = %e, "compile: the semantic names lookup did not finish; worlds stay unresolved");
            drop_worlds(rows, problems, |_| {
                Some("the revision's semantic names could not be read, so this world was not resolved".into())
            });
        }
    }
}

/// Drops every world row naming something outside `names` and records one problem for it.
///
/// `None` is "no semantic model": every world is dropped. A name resolves against measures and
/// dimensions alike. A name a stage lists in `derived` resolves locally, for that stage's own
/// lists and for the targets living on it.
pub(crate) fn resolve(
    rows: &mut Vec<CompiledRow>,
    names: Option<&SemanticNames>,
    problems: &mut Vec<FileFailure>,
) {
    drop_worlds(rows, problems, |w| unresolved(w, names));
}

/// Drops each world row `why` gives a reason for, recording that reason as its problem.
fn drop_worlds(
    rows: &mut Vec<CompiledRow>,
    problems: &mut Vec<FileFailure>,
    why: impl Fn(&CompiledAirdynamicWorld) -> Option<String>,
) {
    rows.retain(|row| {
        let CompiledRow::AirdynamicWorld(w) = row else {
            return true;
        };
        let Some(message) = why(w) else {
            return true;
        };
        problems.push(FileFailure {
            path: w.file_path.clone(),
            kind: FailureKind::Validation,
            message,
        });
        false
    });
}

/// The problem text for the first name `w` cannot resolve, or `None` when every name does.
fn unresolved(w: &CompiledAirdynamicWorld, names: Option<&SemanticNames>) -> Option<String> {
    let Some(names) = names else {
        return Some("the revision has no semantic model to resolve this world against".into());
    };
    let def = match parse_world(&w.source) {
        Ok(def) => def,
        Err(e) => return Some(e.to_string()),
    };
    let (path, name) = references(&def)
        .into_iter()
        .find(|(_, name, local)| !local && !names.has(name))
        .map(|(path, name, _)| (path, name))?;
    Some(format!(
        "{path} names {name:?}, which the revision's semantic model does not define"
    ))
}

type Refs<'a> = Vec<(String, &'a str, bool)>;

/// Every semantic name a world uses, as `(path, name, resolves_locally)`. A name is local when
/// the stage it belongs to declares it in `derived`.
fn references(def: &WorldDef) -> Refs<'_> {
    let mut out = Refs::new();
    for (i, stage) in def.stages.iter().enumerate() {
        stage_refs(i, stage, &mut out);
    }
    for (i, t) in def.targets.iter().enumerate() {
        let derived = def.stages.iter().find(|s| s.name == t.stage);
        let local = |n: &str| derived.is_some_and(|s| s.derived.iter().any(|d| d == n));
        out.push((format!("targets[{i}].actual"), &t.actual, local(&t.actual)));
        if let Some(w) = &t.value_weight {
            out.push((format!("targets[{i}].value_weight"), w, local(w)));
        }
    }
    for (i, p) in def.producers.iter().enumerate() {
        for (j, n) in p.rows.iter().flatten().enumerate() {
            out.push((format!("producers[{i}].rows[{j}]"), n, false));
        }
        if let Some(n) = &p.issued_at {
            out.push((format!("producers[{i}].issued_at"), n, false));
        }
    }
    if let Some(d) = &def.decisions {
        let columns = [
            ("recommended", Some(&d.recommended)),
            ("taken", Some(&d.taken)),
            ("propensity", d.propensity.as_ref()),
            ("arm", d.arm.as_ref()),
            ("policy_version", d.policy_version.as_ref()),
        ];
        push_named(&mut out, "decisions", &columns, |_| false);
    }
    out
}

fn stage_refs<'a>(i: usize, stage: &'a StageDef, out: &mut Refs<'a>) {
    let local = |n: &str| stage.derived.iter().any(|d| d == n);
    let at = format!("stages[{i}]");
    for (field, list) in [
        ("context", &stage.context),
        ("state", &stage.state),
        ("action", &stage.action),
        ("reward", &stage.reward),
        ("auxiliary", &stage.auxiliary),
    ] {
        for (j, n) in list.iter().enumerate() {
            out.push((format!("{at}.{field}[{j}]"), n, local(n)));
        }
    }
    let singles = [
        ("grain.entity", Some(&stage.grain.entity)),
        ("grain.time", Some(&stage.grain.time)),
        ("group", stage.group.as_ref()),
    ];
    push_named(out, &at, &singles, local);
}

fn push_named<'a>(
    out: &mut Refs<'a>,
    at: &str,
    fields: &[(&str, Option<&'a String>)],
    local: impl Fn(&str) -> bool,
) {
    for (field, n) in fields {
        if let Some(n) = n {
            out.push((format!("{at}.{field}"), n, local(n)));
        }
    }
}

#[cfg(test)]
#[path = "airdynamic_check_tests.rs"]
mod tests;
