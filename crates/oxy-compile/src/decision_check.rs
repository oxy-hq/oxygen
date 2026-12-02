//! Decision files that cannot resolve are refused at compile.
//!
//! A `*.decision.yml` may reference a provisional `*.control.yml` and only narrow
//! it (`parameters.search:`). Whether that holds depends on the control file of
//! the *same revision*, so it cannot be decided file by file at read time: a
//! stored decision whose control schema later changed would resolve differently
//! from the one that was checked. Compile has both in hand, so it runs the real
//! `oxy_decision` resolution and records a per-file failure naming the problem
//! (widening a bound, an unknown parameter, a missing control file).
//!
//! The check does not store the resolved spec: the row keeps the file as
//! authored and the runtime resolves it again against the same revision.

use oxy_decision_wire::file::{ParametersDecl, parse_control, parse_file, resolve};

use crate::compile::{
    CompiledControlSchema, CompiledDecision, CompiledRow, ControlFiles, compile_named_yaml,
    parse_yaml,
};
use crate::outcome::{FailureKind, FileFailure};
use crate::walker::DiscoveredFile;

/// Resolve `decision_yaml`; `control_lookup` maps the `schema:` string as authored
/// to that control file's YAML, or `None` when the revision has no such file.
pub fn check<'a>(
    decision_yaml: &str,
    control_lookup: &dyn Fn(&str) -> Option<&'a str>,
) -> Result<(), String> {
    let file = parse_file(decision_yaml).map_err(|e| e.to_string())?;
    let control = match &file.parameters {
        ParametersDecl::Inline(_) => None,
        ParametersDecl::Schema { schema, .. } => {
            let yaml = control_lookup(schema).ok_or_else(|| {
                format!(
                    "parameters.schema `{schema}` names a control file that this revision does \
                     not contain (paths are relative to the decision file's directory, and a \
                     `*.control.yml` is compiled only beside a `.decision.yml` of the same stem)"
                )
            })?;
            Some(parse_control(yaml).map_err(|e| format!("control file `{schema}`: {e}"))?)
        }
    };
    resolve(&file, control.as_ref())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `schema` joined onto `dir` (a workspace-relative directory, `""` for the
/// root) with `.` and `..` folded away, so it can be looked up by the control
/// file's workspace-relative path. A `..` past the root is dropped.
pub fn resolve_relative(dir: &str, schema: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in schema.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_paths_resolve_against_the_decision_directory() {
        assert_eq!(
            resolve_relative("decisions", "../controls/a.control.yml"),
            "controls/a.control.yml"
        );
        assert_eq!(resolve_relative("", "a.control.yml"), "a.control.yml");
        assert_eq!(
            resolve_relative("a/b", "./c/../d.control.yml"),
            "a/b/d.control.yml"
        );
        assert_eq!(
            resolve_relative("a", "../../x.control.yml"),
            "x.control.yml"
        );
    }
}

/// A decision file compiles only if it resolves against the control schema of
/// this same revision ([`crate::decision_check`]).
pub(crate) fn compile_decision(
    file: &DiscoveredFile,
    content: &str,
    controls: &ControlFiles,
) -> Result<Vec<CompiledRow>, FileFailure> {
    let dir = file.rel_path.rsplit_once('/').map_or("", |(d, _)| d);
    check(content, &|schema| {
        controls
            .get(&resolve_relative(dir, schema))
            .map(String::as_str)
    })
    .map_err(|message| FileFailure {
        path: file.rel_path.clone(),
        kind: FailureKind::Validation,
        message,
    })?;
    let file_sha256 = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(content.as_bytes()));
    compile_named_yaml(file, content, |name, file_path, def| {
        CompiledRow::Decision(CompiledDecision {
            name,
            file_path,
            file_sha256: file_sha256.clone(),
            definition: def,
        })
    })
}

pub(crate) fn compile_control_schema(
    file: &DiscoveredFile,
    content: &str,
) -> Result<Vec<CompiledRow>, FileFailure> {
    oxy_decision_wire::file::parse_control(content).map_err(|e| FileFailure {
        path: file.rel_path.clone(),
        kind: FailureKind::Validation,
        message: e.to_string(),
    })?;
    let definition = parse_yaml(file, content)?;
    Ok(vec![CompiledRow::ControlSchema(CompiledControlSchema {
        file_path: file.rel_path.clone(),
        definition,
    })])
}
