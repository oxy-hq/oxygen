//! Per-model token pricing, re-exported from `oxy_shared::llm_pricing` at its
//! old path (domain R7: it moved beside the Anthropic rows it composes, so
//! `oxy-usage-report` reads it without naming this crate).

pub use oxy_shared::llm_pricing::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_is_priced() {
        // The platform default must always resolve to a rate — otherwise every
        // fall-through run (LlmClient::new, empty model_ref) silently reports a
        // "cost unavailable". Guards against the default drifting to an id this
        // table doesn't know.
        assert!(
            rates_for(crate::DEFAULT_MODEL).is_some(),
            "DEFAULT_MODEL {} has no pricing entry",
            crate::DEFAULT_MODEL
        );
    }
}
