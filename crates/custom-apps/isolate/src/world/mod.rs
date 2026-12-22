//! The Airdynamic world host: [`WorldHost`] opens a world's module on the
//! decision isolate, which runs it in world mode.

mod host;
#[cfg(test)]
mod host_tests;

pub use host::WorldHost;
