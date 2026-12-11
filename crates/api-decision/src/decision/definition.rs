//! A run's definition, read from the compile boundary (ruling R15): the revision's
//! `decision_definitions` row and the control schema it names, parsed and resolved into the
//! spec the engine runs. Never the workspace FS, never a `ConfigManager`.

use oxy_decision::DecisionSpec;
use oxy_decision::file::{DecisionFile, parse_stored_control, parse_stored_file, resolve};
use oxy_decision::spec::ParameterSpec;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// A definition ready to run, and what pins it.
#[derive(Debug, Clone)]
pub struct Definition {
    pub file: DecisionFile,
    pub spec: DecisionSpec,
    /// sha256 of the decision file as compiled, and of the keys this read dropped when it
    /// dropped any ([`pin_hash`]): what a resume proves it reads the same of.
    pub spec_hash: String,
    /// `<revision_id>:<sha256 of the control schema>`, when the file names one.
    pub control_schema_revision: Option<String>,
    /// Keys the stored rows hold that this binary does not know, by path (`control.` for
    /// the control schema's): a newer binary compiled them, and this run reads without them
    /// (DE-14). Empty in the ordinary case.
    pub ignored_keys: Vec<String>,
}

/// Hex sha256 of `v` with every object's keys sorted, so the same data hashes the same
/// whatever order a module built it in.
pub fn hash_json(v: &Value) -> String {
    hex::encode(Sha256::digest(canonical(v).to_string().as_bytes()))
}

fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let sorted: Map<String, Value> = (keys.into_iter())
                .map(|k| (k.clone(), canonical(&m[k])))
                .collect();
            Value::Object(sorted)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// Read and resolve `name` at `revision_id`. `Err` names what is wrong: not found, does not
/// parse, or does not resolve against its control schema.
pub async fn load(revision_id: Uuid, name: &str) -> Result<Definition, String> {
    let found = crate::decision::compiled::resolve_decision_at(revision_id, name)
        .await
        .map_err(|e| format!("reading decision `{name}`: {e}"))?;
    let Some((row, control)) = found else {
        return Err(format!(
            "decision `{name}` was not found at revision {revision_id}"
        ));
    };
    from_rows(
        revision_id,
        name,
        &row.definition,
        control.map(|c| c.definition),
    )
}

/// [`load`] over rows already read.
pub fn from_rows(
    revision_id: Uuid,
    name: &str,
    definition: &Value,
    control: Option<Value>,
) -> Result<Definition, String> {
    let invalid = |e: String| format!("decision `{name}` is invalid: {e}");
    // A JSON document is a YAML document: the parsers take the row as compiled. The compile
    // read it strictly; this read drops a key only a newer binary knows (DE-14).
    let (file, mut ignored_keys) =
        parse_stored_file(&definition.to_string()).map_err(|e| invalid(e.to_string()))?;
    let schema = match control.as_ref() {
        Some(c) => {
            let (schema, ignored) =
                parse_stored_control(&c.to_string()).map_err(|e| invalid(e.to_string()))?;
            ignored_keys.extend(ignored.into_iter().map(|k| format!("control.{k}")));
            Some(schema)
        }
        None => None,
    };
    if !ignored_keys.is_empty() {
        tracing::warn!(
            decision = name,
            %revision_id,
            ignored_keys = ?ignored_keys,
            "decision compiled by a newer Oxy: reading it without the keys this binary does not know"
        );
    }
    let spec = resolve(&file, schema.as_ref()).map_err(|e| invalid(e.to_string()))?;
    Ok(Definition {
        file,
        spec,
        spec_hash: pin_hash(definition, &ignored_keys),
        control_schema_revision: control.map(|c| format!("{revision_id}:{}", hash_json(&c))),
        ignored_keys,
    })
}

/// What pins the spec a run reads (DE-14). A read that dropped keys runs a different spec
/// from one that read the row whole, so its hash covers what it dropped: a resume across
/// binaries that read one row differently is refused (`pin::SPEC_CHANGED`) rather than
/// mixing batches of both specs in one answer. A whole read hashes the row, as before.
fn pin_hash(definition: &Value, ignored_keys: &[String]) -> String {
    match ignored_keys {
        [] => hash_json(definition),
        dropped => {
            let mut dropped = dropped.to_vec();
            dropped.sort_unstable();
            hash_json(&json!({ "definition": definition, "ignored_keys": dropped }))
        }
    }
}

/// The resolved bounds the run searches, stored on the run: per parameter its type and
/// bounds, and whether the search holds it.
pub fn parameter_space(spec: &DecisionSpec) -> Value {
    let params: Map<String, Value> = (spec.parameters.iter())
        .map(|(name, p)| {
            let mut v = match p {
                ParameterSpec::Number { min, max, step, .. } => {
                    json!({ "type": "number", "min": min, "max": max, "step": step })
                }
                ParameterSpec::Int { min, max, .. } => {
                    json!({ "type": "int", "min": min, "max": max })
                }
                ParameterSpec::Bool { .. } => json!({ "type": "bool" }),
                ParameterSpec::Enum { values, .. } => json!({ "type": "enum", "values": values }),
            };
            v["held"] = Value::Bool(spec.held.contains(name));
            (name.clone(), v)
        })
        .collect();
    Value::Object(params)
}
