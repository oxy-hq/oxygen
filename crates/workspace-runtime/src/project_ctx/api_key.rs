//! A model's API key (depth G5a: out of `project_ctx::resolve_model_impl`).

/// A model's API key: the inline one when the config carries it (Ollama), else
/// `key_var` from the secret store, else the environment (never for a withheld
/// name). Out of `resolve_model_impl` in depth G5a, unchanged.
pub(super) async fn resolve_api_key(
    secrets: &dyn oxy_config::secret_resolver::SecretResolver,
    inline: Option<String>,
    key_var: Option<&str>,
) -> Option<String> {
    if let Some(inline) = inline {
        Some(inline)
    } else if let Some(kv) = key_var {
        secrets
            .resolve_secret(kv)
            .await
            .ok()
            .flatten()
            .or_else(|| crate::connector::env_fallback(secrets, kv))
    } else {
        None
    }
}
