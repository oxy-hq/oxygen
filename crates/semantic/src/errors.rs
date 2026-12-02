//! The semantic model's error type, owned here since domain V3 (it lived in
//! `oxy-shared`, re-exported here). `oxy-semantic` is a kernel contract and
//! may name no other kernel crate, so it no longer depends on `oxy-shared`.
//! `OxyError` keeps its own `SemanticLayerError` variant over oxy-shared's copy
//! of this enum: no caller converts this one into it (every caller maps it to a
//! message), and a `From` between the two would have to live in one of the two
//! kernel crates, which is the edge this removed. `errors_tests.rs` pins the
//! messages to oxy-shared's, byte for byte.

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

#[cfg(test)]
#[path = "errors_tests.rs"]
mod tests;
