//! YAML schema for `.airway.yml` pipeline specs.
//!
//! The spec is kernel vocabulary, `oxy_config::airway_spec`, since the domain
//! backlog moved it there so a surface that only reads a compiled pipeline's
//! shape need not name this crate. Re-exported here at its old paths. A spec
//! error converts into [`crate::AirwayError::Other`] with the same text.

pub use oxy_config::airway_spec::{
    AirwayPipelineSpec, AirwaySpecError, DestinationConfig, DestinationRef, DestinationSpec,
    MAX_CONCURRENCY, RESERVED_NAME_PREFIX, SourceConfig,
};

impl From<AirwaySpecError> for crate::AirwayError {
    fn from(e: AirwaySpecError) -> Self {
        crate::AirwayError::Other(e.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel spells the reserved prefix itself (it names no agentic
    /// crate); it must stay the one `agentic_core::preview_names` reserves.
    #[test]
    fn the_reserved_name_prefix_is_the_preview_prefix() {
        assert_eq!(
            RESERVED_NAME_PREFIX,
            agentic_core::preview_names::PREVIEW_PREFIX
        );
    }

    /// A spec error reads exactly as the `AirwayError::Other` it was.
    #[test]
    fn a_spec_error_keeps_its_text_as_an_airway_error() {
        let err = AirwayPipelineSpec::from_yaml_str(
            "name: \"\"\nsource:\n  kind: memory\ndestination:\n  kind: memory\n",
        )
        .unwrap_err();
        let text = err.to_string();
        let airway: crate::AirwayError = err.into();
        assert_eq!(airway.to_string(), text);
        assert_eq!(text, "airway: airway pipeline `name` must not be empty");
    }
}
