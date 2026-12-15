//! A model-call gate for tests that never stop a call (G3).
//!
//! Every `RuntimeHost` takes the gate its runs' model clients pass as a
//! required value, and the real one (`oxy-server`'s `PgLlmCallGate`) lives in
//! the composition root, which most test crates do not depend on. A test that
//! builds a host but does not exercise the kill switch takes this one,
//! `#[path]`-included the way `no_monitoring` is. Test-only: it is never
//! compiled into a library.
//!
//! It admits every call and records none, which is what a run did before its
//! clients were gated. A test of the switch itself passes the real gate, or a
//! fake that refuses.

use std::sync::Arc;

use agentic_core::llm::{LlmCallGate, LlmCallUsage, LlmCaller, LlmRecordError, LlmRefusal};

/// Admits every call, records nothing.
pub(crate) struct OpenLlmGate;

#[async_trait::async_trait]
impl LlmCallGate for OpenLlmGate {
    async fn admit(&self, _caller: &LlmCaller) -> Result<(), LlmRefusal> {
        Ok(())
    }

    async fn record(
        &self,
        _caller: &LlmCaller,
        _usage: &LlmCallUsage,
    ) -> Result<(), LlmRecordError> {
        Ok(())
    }
}

/// The gate, as a `RuntimeHostParts` field takes it.
pub(crate) fn gate() -> Arc<dyn LlmCallGate> {
    Arc::new(OpenLlmGate)
}
