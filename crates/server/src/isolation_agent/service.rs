//! The proxy as a process service: configured at boot and bound at boot on a
//! process that runs tasks (see [`ProcessProxy::bind_at_boot`]); the first use
//! binds it too, if the boot bind failed.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use oxy_surface_core::config::IsolationProxyConfig;
use tokio::net::TcpListener;
use tokio::sync::OnceCell;

use super::credential::ModelCredentials;
use super::proxy::{self, ProxyState};
use crate::isolation_run_tokens::{PgRunTokens, RunTokenStore};

const DEFAULT_UPSTREAM: &str = "https://api.anthropic.com";
/// A silent provider connection is cut after this, between reads.
const PROVIDER_READ_TIMEOUT: Duration = Duration::from_secs(120);

/// The proxy: where run tokens are kept and where a guest calls it.
pub struct ModelProxy {
    /// The shared store every worker's proxy checks tokens against.
    pub tokens: Arc<dyn RunTokenStore>,
    /// `http://<OXY_ISOLATION_PROXY_HOST>:<port>`, what `ANTHROPIC_BASE_URL`
    /// is set to: the address a guest calls (the Service that balances across
    /// the workers), not necessarily this process.
    pub base_url: String,
}

/// Where the executor gets the proxy: the process's, or a test's.
#[async_trait]
pub trait ProxySource: Send + Sync {
    async fn proxy(&self) -> Result<Arc<ModelProxy>, String>;
}

struct Settings {
    port: u16,
    host: String,
    upstream: String,
    max_in_flight: usize,
}

static SETTINGS: OnceLock<Option<Settings>> = OnceLock::new();
static PROXY: OnceCell<Arc<ModelProxy>> = OnceCell::const_new();

/// Keep the proxy settings, at boot. A port that is not one, or a port with
/// no host, refuses the boot; neither set is a process with no proxy.
pub(crate) fn install(config: &IsolationProxyConfig) -> Result<(), String> {
    if let Some(scheme) = &config.ignored_port_scheme {
        tracing::warn!(
            scheme = %scheme,
            "OXY_ISOLATION_PROXY_PORT looks like a Kubernetes Service variable, not a port, and was ignored"
        );
    }
    let _ = SETTINGS.set(settings(config)?);
    Ok(())
}

/// The settings `config` describes, or why the boot is refused.
fn settings(config: &IsolationProxyConfig) -> Result<Option<Settings>, String> {
    let settings = match (&config.port, &config.host) {
        (None, None) => None,
        (Some(port), Some(host)) => Some(Settings {
            port: port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| format!("OXY_ISOLATION_PROXY_PORT={port:?} is not a port"))?,
            host: host.clone(),
            upstream: config
                .upstream
                .clone()
                .unwrap_or_else(|| DEFAULT_UPSTREAM.to_string())
                .trim_end_matches('/')
                .to_string(),
            max_in_flight: max_in_flight(config.max_in_flight.as_deref())?,
        }),
        _ => {
            return Err(
                "OXY_ISOLATION_PROXY_PORT and OXY_ISOLATION_PROXY_HOST are set together or not at all"
                    .to_string(),
            );
        }
    };
    Ok(settings)
}

/// `OXY_ISOLATION_PROXY_MAX_IN_FLIGHT`, or the default: a positive count no
/// larger than [`proxy::MAX_IN_FLIGHT_CEILING`], else the boot is refused.
fn max_in_flight(value: Option<&str>) -> Result<usize, String> {
    let Some(value) = value else {
        return Ok(proxy::DEFAULT_MAX_IN_FLIGHT);
    };
    value
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=proxy::MAX_IN_FLIGHT_CEILING).contains(n))
        .ok_or_else(|| {
            format!(
                "OXY_ISOLATION_PROXY_MAX_IN_FLIGHT={value:?} is not a count from 1 to {}",
                proxy::MAX_IN_FLIGHT_CEILING
            )
        })
}

/// The process's proxy: bound at boot (or on first use), on every interface of the pod
/// (the firewall, not the bind, decides who may call). It serves any run's
/// token, so it needs the means to resolve a workspace's key.
pub struct ProcessProxy {
    pub credentials: Arc<dyn ModelCredentials>,
}

impl ProcessProxy {
    /// Start listening now, on a process with proxy settings. The guest calls
    /// a Service that balances across every worker, so a worker must listen
    /// before it has run a task of its own. A failed bind is logged and
    /// retried by the first task that needs the proxy.
    pub fn bind_at_boot(&self) {
        if !matches!(SETTINGS.get(), Some(Some(_))) {
            return;
        }
        let proxy = Self {
            credentials: self.credentials.clone(),
        };
        agentic_core::hub_task::spawn_with_hub(async move {
            if let Err(e) = proxy.proxy().await {
                tracing::error!(error = %e, "the isolation model proxy did not start at boot");
            }
        });
    }
}

#[async_trait]
impl ProxySource for ProcessProxy {
    async fn proxy(&self) -> Result<Arc<ModelProxy>, String> {
        let Some(Some(settings)) = SETTINGS.get() else {
            return Err("the model proxy is not configured (OXY_ISOLATION_PROXY_PORT)".to_string());
        };
        PROXY
            .get_or_try_init(|| bind(settings, self.credentials.clone()))
            .await
            .map(Arc::clone)
    }
}

async fn bind(
    settings: &Settings,
    credentials: Arc<dyn ModelCredentials>,
) -> Result<Arc<ModelProxy>, String> {
    let listener = TcpListener::bind(("0.0.0.0", settings.port))
        .await
        .map_err(|e| format!("the model proxy could not listen on {}: {e}", settings.port))?;
    let tokens = PgRunTokens::process_pool();
    let client = oxy_http::builder(oxy_http::Deadline::BetweenReads(PROVIDER_READ_TIMEOUT))
        .build()
        .map_err(|e| format!("the model proxy's client: {e}"))?;
    let router = proxy::router(
        ProxyState::new(
            tokens.clone(),
            credentials,
            crate::llm_call_gate::PgLlmCallGate::process_pool(),
            client,
            settings.upstream.clone(),
        )
        .with_max_in_flight(settings.max_in_flight),
    );
    agentic_core::hub_task::spawn_with_hub(async move {
        if let Err(e) = axum::serve(listener, router).await {
            tracing::error!(error = %e, "the model proxy stopped");
        }
    });
    tracing::info!(port = settings.port, "isolation model proxy listening");
    Ok(Arc::new(ModelProxy {
        tokens,
        base_url: format!("http://{}:{}", settings.host, settings.port),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(port: Option<&str>, host: Option<&str>) -> IsolationProxyConfig {
        IsolationProxyConfig {
            port: port.map(Into::into),
            host: host.map(Into::into),
            upstream: None,
            max_in_flight: None,
            ignored_port_scheme: None,
        }
    }

    /// The config a process reads from `OXY_ISOLATION_PROXY_PORT` and `_HOST`.
    fn from_env(port: Option<&str>, host: Option<&str>) -> IsolationProxyConfig {
        let (port, host) = (port.map(String::from), host.map(String::from));
        IsolationProxyConfig::parse(&move |k: &str| match k {
            "OXY_ISOLATION_PROXY_PORT" => port.clone(),
            "OXY_ISOLATION_PROXY_HOST" => host.clone(),
            _ => None,
        })
    }

    const SERVICE_LINK: &str = "tcp://172.20.168.10:8089";

    #[test]
    fn a_service_link_port_with_no_host_is_a_process_with_no_proxy() {
        let settings = settings(&from_env(Some(SERVICE_LINK), None));
        assert!(matches!(settings, Ok(None)));
    }

    #[test]
    fn a_service_link_port_with_a_host_is_still_refused() {
        let err = settings(&from_env(Some(SERVICE_LINK), Some("10.0.0.1"))).err();
        assert_eq!(
            err.as_deref(),
            Some(
                "OXY_ISOLATION_PROXY_PORT and OXY_ISOLATION_PROXY_HOST are set together or not at all"
            )
        );
    }

    #[test]
    fn a_real_port_with_a_host_is_a_proxy() {
        let settings = settings(&from_env(Some("8089"), Some("10.0.0.1")));
        assert!(matches!(settings, Ok(Some(Settings { port: 8089, .. }))));
    }

    #[test]
    fn max_in_flight_is_the_default_or_a_count_in_range() {
        assert_eq!(max_in_flight(None), Ok(proxy::DEFAULT_MAX_IN_FLIGHT));
        assert_eq!(max_in_flight(Some("64")), Ok(64));
        assert_eq!(max_in_flight(Some("128")), Ok(128));
        for bad in ["0", "129", "-1", "many"] {
            assert!(max_in_flight(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_port_with_no_host_or_a_bad_port_refuses_the_boot() {
        assert!(install(&cfg(Some("8089"), None)).is_err());
        assert!(install(&cfg(None, Some("10.0.0.1"))).is_err());
        assert!(install(&cfg(Some("http"), Some("10.0.0.1"))).is_err());
        assert!(install(&cfg(Some("0"), Some("10.0.0.1"))).is_err());
        assert!(install(&cfg(None, None)).is_ok());
    }
}
