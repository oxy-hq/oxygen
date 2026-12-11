//! The `*.decision.yml` file as authored: the spec plus what only the file carries
//! (`limits`) and `parameters` as either the inline resolved shape or a reference to a
//! control schema that the spec may only narrow (design §4.2).
//!
//! The referenced file is a lever file (`*.control-schema.yml`, the shape a team writes for
//! its levers) or the older provisional `*.control.yml`; [`parse_control`] reads both. See
//! `internal-docs/decision-engine.md`.
//!
//! [`resolve`] turns a file into the inline-shape [`DecisionSpec`] the engine runs, so the
//! pure engine only ever sees resolved parameters.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_yaml::Value;

use crate::keys::Keys;
use crate::spec::{DecisionSpec, ParameterSpec, SpecError};

mod control;
mod lever_file;
mod resolve;

pub use control::{ControlSchema, parse_control, parse_stored_control};
pub use resolve::{MAX_LOOKBACK, resolve};

/// A `*.decision.yml` file. `spec` is every `DecisionSpec` key (its `parameters` empty:
/// they live in [`DecisionFile::parameters`] until [`resolve`]). `serde` cannot combine
/// `flatten` with `deny_unknown_fields`, so the file is split by key and the rest handed to
/// `DecisionSpec`'s own deserializer: no key list is duplicated and an unknown key is refused
/// there.
#[derive(Clone, Debug, PartialEq)]
pub struct DecisionFile {
    pub limits: Option<Limits>,
    pub parameters: ParametersDecl,
    pub spec: DecisionSpec,
}

/// Keys a decision file no longer takes, each with what replaced it: a decision belongs to
/// no app, and apps list the decisions they use (`oxy-app.json`'s `decisions`).
const RETIRED: [(&str, &str); 2] = [
    (
        "app",
        "a decision belongs to no app: list it in each app's oxy-app.json `decisions` instead",
    ),
    (
        "shares",
        "the levers an app owns are listed in its oxy-app.json `decisions` block",
    ),
];

/// Run limits the file asks for (checked by the runtime against its own ceilings).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_cells: Option<u64>,
    pub wall_seconds: Option<u64>,
    pub heap_mb: Option<u32>,
}

/// `parameters:` as authored: a map without `schema:` is the inline resolved shape.
#[derive(Clone, Debug, PartialEq)]
pub enum ParametersDecl {
    Inline(BTreeMap<String, ParameterSpec>),
    Schema {
        schema: String,
        search: BTreeMap<String, SearchNarrowing>,
    },
}

/// What a `search:` entry may do to a schema parameter: tighten it, never widen it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchNarrowing {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub per_entity: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SchemaRef {
    schema: String,
    #[serde(default)]
    search: BTreeMap<String, SearchNarrowing>,
}

fn fail(message: impl ToString) -> SpecError {
    SpecError {
        problems: vec![message.to_string()],
    }
}

fn parameters_decl(value: Value, keys: &mut Keys) -> Result<ParametersDecl, String> {
    let is_ref = value.get("schema").is_some();
    let err = |e: serde_yaml::Error| format!("parameters: {e}");
    match is_ref {
        true => {
            let r: SchemaRef = keys.read("parameters", value).map_err(err)?;
            Ok(ParametersDecl::Schema {
                schema: r.schema,
                search: r.search,
            })
        }
        false => (keys.read("parameters", value))
            .map(ParametersDecl::Inline)
            .map_err(err),
    }
}

/// Parse a `*.decision.yml` document without resolving or validating it. Strict: an
/// unknown key anywhere fails it. The compile's read.
pub fn parse_file(yaml: &str) -> Result<DecisionFile, SpecError> {
    parse_file_with(yaml, &mut Keys::strict())
}

/// Parse a decision file as the compile stored it, for a run: a key this binary does not
/// know (the row was compiled by a newer one) is dropped rather than failing the run, and
/// returned by its path for the caller to report (DE-14). Anything else fails as
/// [`parse_file`] does.
pub fn parse_stored_file(yaml: &str) -> Result<(DecisionFile, Vec<String>), SpecError> {
    let mut keys = Keys::lenient();
    let file = parse_file_with(yaml, &mut keys)?;
    Ok((file, keys.ignored))
}

fn parse_file_with(yaml: &str, keys: &mut Keys) -> Result<DecisionFile, SpecError> {
    let mut root: Value = serde_yaml::from_str(yaml).map_err(fail)?;
    let inline = (root.get("parameters")).is_some_and(|p| p.get("schema").is_none());
    if inline {
        // As `spec::parse` reads it: a parameter's `per_entity:` joins the spec's list.
        let problems = crate::spec::move_per_entity(&mut root);
        if !problems.is_empty() {
            return Err(SpecError { problems });
        }
    }
    let map = root
        .as_mapping_mut()
        .ok_or_else(|| fail("a decision file must be a mapping"))?;
    for (key, instead) in RETIRED {
        if map.contains_key(key) {
            return Err(fail(format!(
                "`{key}:` is no longer a decision key: {instead}"
            )));
        }
    }
    let mut take = |key: &str| map.remove(key);
    let limits = take("limits")
        .map(|v| keys.read::<Limits>("limits", v))
        .transpose()
        .map_err(|e| fail(format!("limits: {e}")))?;
    let decl = take("parameters").ok_or_else(|| fail("missing field `parameters`"))?;
    let parameters = parameters_decl(decl, keys).map_err(fail)?;
    map.insert("parameters".into(), Value::Mapping(Default::default()));
    let spec = keys.read("", root).map_err(fail)?;
    Ok(DecisionFile {
        limits,
        parameters,
        spec,
    })
}
