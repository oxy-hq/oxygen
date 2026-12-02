//! The semantic layer's error type as `OxyError` carries it. Owned here, not by
//! `oxy-semantic`, so the bottom crate never depends on another to name it in
//! `OxyError` (`internal-docs/domain-boundaries.md` L1). Since domain V3
//! `oxy-semantic` holds its own copy rather than re-exporting this one (a kernel
//! contract names no other kernel crate); its tests pin the two to the same
//! messages.

use std::fmt;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SemanticLayerError {
    ConfigurationError(String),
    IOError(String),
    ParsingError(String),
    ValidationError(String),
    VariableError(String),
}

impl fmt::Display for SemanticLayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SemanticLayerError::ConfigurationError(msg) => {
                write!(f, "Configuration error: {}", msg)
            }
            SemanticLayerError::IOError(msg) => write!(f, "IO error: {}", msg),
            SemanticLayerError::ParsingError(msg) => write!(f, "Parsing error: {}", msg),
            SemanticLayerError::ValidationError(msg) => write!(f, "Validation error: {}", msg),
            SemanticLayerError::VariableError(msg) => write!(f, "Variable error: {}", msg),
        }
    }
}
