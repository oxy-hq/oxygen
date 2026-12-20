//! The isolation port this process hands its isolated work: one
//! `Arc<dyn oxy_isolation::Isolation>`, chosen once at boot from the
//! environment (`internal-docs/isolation-port.md`).
//!
//! | `OXY_ISOLATION_BACKEND` | Port |
//! | --- | --- |
//! | unset, empty or `none` | [`UnconfiguredIsolation`]: every acquire is refused |
//! | `kubernetes` | `KubeIsolation` over the pod's own ServiceAccount, `OXY_ISOLATION_NAMESPACE` and `OXY_ISOLATION_PROFILES` |
//! | `agentcore` | `AgentCoreIsolation`: Amazon Bedrock AgentCore Code Interpreter sessions (a trial), `OXY_ISOLATION_PROFILES` as `name=interpreter:network`, `OXY_ISOLATION_AGENTCORE_REGION` |
//! | `local` | `LocalIsolation`: child processes on this node. Refused unless `OXY_ISOLATION_ALLOW_LOCAL=1`, because it isolates nothing |
//!
//! A value the process cannot use refuses the boot, naming it: a worker that
//! was meant to isolate work never starts without the means to. The port is
//! never an `Option`, and nothing falls back to running the work in process.
//!
//! Whatever the backend, the port is wrapped in [`Metered`], so every acquire,
//! refusal, exec and release is a `tracing` event (target `isolation_usage`)
//! with its owner: the audit and usage record until an audit table takes it.

use std::sync::{Arc, OnceLock};

use oxy_isolation::{Isolation, Metered, UnconfiguredIsolation, UsageEvent, UsageSink};
use oxy_surface_core::config::IsolationConfig;

static PORT: OnceLock<Arc<dyn Isolation>> = OnceLock::new();

/// Build the port from the boot config's `OXY_ISOLATION_*` and keep it, at
/// boot (`boot_config::init`). A second call keeps the first port.
pub(crate) fn install(config: &IsolationConfig) -> Result<(), String> {
    let port = metered(from_config(config)?);
    let backend = port.backend();
    if PORT.set(port).is_ok() {
        tracing::info!(
            backend = backend.name,
            level = ?backend.level,
            "isolation port installed"
        );
    }
    Ok(())
}

/// The port. A process that never ran [`install`] (a test, a one-shot
/// command) gets the unconfigured one, which refuses every acquire.
pub(crate) fn port() -> Arc<dyn Isolation> {
    PORT.get_or_init(|| metered(Arc::new(UnconfiguredIsolation)))
        .clone()
}

fn metered(port: Arc<dyn Isolation>) -> Arc<dyn Isolation> {
    Arc::new(Metered::new(port, Arc::new(TracingUsage)))
}

/// The usage record as `tracing` events. Logs the program and the size of
/// its arguments, never the arguments themselves: code or a tenant's values
/// may be in them.
struct TracingUsage;

impl UsageSink for TracingUsage {
    fn record(&self, event: UsageEvent) {
        match event {
            UsageEvent::Acquired {
                env_id,
                backend,
                level,
                owner,
                profile,
                purpose,
                waited,
                reattached,
            } => {
                oxy_telemetry::metrics::record::isolation_acquire(
                    &profile.to_string(),
                    Some(waited),
                );
                oxy_telemetry::metrics::record::isolation_env_held(&profile.to_string(), 1);
                tracing::info!(
                    target: "isolation_usage",
                    event = "acquired",
                    %env_id, backend, ?level, ?owner, %profile, %purpose,
                    waited_ms = waited.as_millis() as u64, reattached,
                )
            }
            UsageEvent::Refused {
                backend,
                owner,
                profile,
                purpose,
                error,
            } => {
                oxy_telemetry::metrics::record::isolation_acquire(&profile.to_string(), None);
                tracing::warn!(
                    target: "isolation_usage",
                    event = "refused",
                    backend, ?owner, %profile, %purpose, %error,
                )
            }
            UsageEvent::Exec {
                env_id,
                owner,
                argv,
                status,
                took,
                stdin_bytes,
                stdout_bytes,
                stderr_bytes,
            } => tracing::info!(
                target: "isolation_usage",
                event = "exec",
                %env_id, ?owner,
                program = argv.first().map(String::as_str).unwrap_or(""),
                args = argv.len().saturating_sub(1),
                arg_bytes = argv.iter().skip(1).map(String::len).sum::<usize>(),
                status = ?status,
                took_ms = took.as_millis() as u64,
                stdin_bytes, stdout_bytes, stderr_bytes,
            ),
            UsageEvent::Released {
                env_id,
                owner,
                profile,
                held,
                cpu_seconds,
                peak_memory_mib,
            } => {
                oxy_telemetry::metrics::record::isolation_env_held(&profile.to_string(), -1);
                tracing::info!(
                target: "isolation_usage",
                event = "released",
                %env_id, ?owner, %profile,
                held_ms = held.as_millis() as u64,
                cpu_seconds = ?cpu_seconds,
                peak_memory_mib = ?peak_memory_mib,
                )
            }
        }
    }
}

/// The port `config` describes.
fn from_config(config: &IsolationConfig) -> Result<Arc<dyn Isolation>, String> {
    match config.backend.as_deref().map(str::trim).unwrap_or("") {
        "" | "none" => Ok(Arc::new(UnconfiguredIsolation)),
        "kubernetes" => {
            let config = oxy_isolation_kube::KubeConfig::from_values(
                config.namespace.as_deref(),
                config.profiles.as_deref(),
            )
            .and_then(|kube| kube.with_per_org_cap(config.per_org_cap.as_deref()))
            .map_err(|e| format!("OXY_ISOLATION_BACKEND=kubernetes: {e}"))?;
            Ok(Arc::new(oxy_isolation_kube::KubeIsolation::in_cluster(
                config,
            )))
        }
        "agentcore" => {
            let config = oxy_isolation_agentcore::AgentCoreConfig::from_values(
                config.agentcore_region.as_deref(),
                config.profiles.as_deref(),
            )
            .map_err(|e| format!("OXY_ISOLATION_BACKEND=agentcore: {e}"))?;
            Ok(Arc::new(oxy_isolation_agentcore::AgentCoreIsolation::new(
                config,
            )))
        }
        "local" => {
            if !config.allow_local {
                return Err(
                    "OXY_ISOLATION_BACKEND=\"local\": runs isolated work as child \
                            processes of this node, which isolates nothing; set \
                            OXY_ISOLATION_ALLOW_LOCAL=1 on a dev box to allow it"
                        .to_string(),
                );
            }
            tracing::warn!("isolation backend is local: isolated work runs as child processes");
            Ok(Arc::new(oxy_isolation_local::LocalIsolation::new(
                oxy_isolation_local::LocalConfig::with_defaults(),
            )))
        }
        other => Err(format!(
            "OXY_ISOLATION_BACKEND=\"{other}\": expected none, kubernetes, agentcore or local"
        )),
    }
}

#[cfg(test)]
mod tests {
    use oxy_surface_core::config::IsolationConfig;

    use super::from_config;

    fn from_env(
        var: &dyn Fn(&str) -> Option<String>,
    ) -> Result<std::sync::Arc<dyn oxy_isolation::Isolation>, String> {
        from_config(&IsolationConfig::parse(var))
    }

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn no_backend_is_the_unconfigured_port() {
        for pairs in [&[][..], &[("OXY_ISOLATION_BACKEND", "none")][..]] {
            let port = from_env(&env(pairs)).expect("boots");
            assert_eq!(port.backend().name, "unconfigured");
        }
    }

    #[test]
    fn local_needs_the_explicit_allow() {
        let refused = from_env(&env(&[("OXY_ISOLATION_BACKEND", "local")]));
        assert!(refused.err().unwrap().contains("OXY_ISOLATION_ALLOW_LOCAL"));
        let allowed = from_env(&env(&[
            ("OXY_ISOLATION_BACKEND", "local"),
            ("OXY_ISOLATION_ALLOW_LOCAL", "1"),
        ]))
        .expect("boots");
        assert_eq!(allowed.backend().name, "local");
    }

    #[test]
    fn agentcore_needs_profiles_that_state_their_mode() {
        let boot = |profiles: Option<&str>| {
            let mut pairs = vec![("OXY_ISOLATION_BACKEND", "agentcore")];
            if let Some(p) = profiles {
                pairs.push(("OXY_ISOLATION_PROFILES", p));
            }
            from_env(&env(&pairs)).err()
        };
        assert!(boot(None).unwrap().contains("OXY_ISOLATION_PROFILES"));
        assert!(boot(Some("probe=x-1:none")).is_some());
        assert!(boot(Some("probe=x-1:sandbox")).is_none());
    }

    #[test]
    fn an_unknown_backend_refuses_the_boot() {
        let refused = from_env(&env(&[("OXY_ISOLATION_BACKEND", "firecracker")]));
        assert!(
            refused
                .err()
                .unwrap()
                .contains("expected none, kubernetes, agentcore or local")
        );
    }
}
