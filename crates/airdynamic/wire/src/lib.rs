//! Persisted codes and the world-file parse error for the Airdynamic engine.
//!
//! Every code here is stored with results; changing one is a data migration.

pub mod codes;
pub mod command;
pub mod error;
pub mod hash;
pub mod ids;
pub mod world;

pub use error::WireError;
