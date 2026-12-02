//! The control schema a decision file's `parameters.schema:` names: every lever's type,
//! bounds and default, declared once for the decisions that tune it.
//!
//! Two shapes are read:
//! - a **lever file** (`*.control-schema.yml`), the file a team writes for its levers on
//!   its own, whether or not any decision tunes them ([`super::lever_file`]);
//! - the provisional `*.control.yml`, `parameters: {name: ParameterSpec}`, which predates
//!   the lever file and stays for decisions already written against it.
//!
//! A document with a top-level `levers:` key is a lever file; any other is the provisional
//! shape.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::fail;
use crate::spec::{ParameterSpec, SpecError};

/// The parameters a decision may tune, and the levers it may not.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlSchema {
    pub parameters: BTreeMap<String, ParameterSpec>,
    /// Levers the file declares that are not decision parameters, each with why: a list
    /// lever (`list<sku>`) has no range to search, so the policy reads its live value from
    /// the app. A `search:` entry naming one is refused with this reason.
    pub not_searchable: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provisional {
    parameters: BTreeMap<String, ParameterSpec>,
}

/// Parse a control schema document of either shape.
pub fn parse_control(yaml: &str) -> Result<ControlSchema, SpecError> {
    let root: serde_yaml::Value = serde_yaml::from_str(yaml).map_err(fail)?;
    if root.get("levers").is_some() {
        return super::lever_file::parse(root);
    }
    let p: Provisional = serde_yaml::from_value(root).map_err(fail)?;
    Ok(ControlSchema {
        parameters: p.parameters,
        not_searchable: BTreeMap::new(),
    })
}
