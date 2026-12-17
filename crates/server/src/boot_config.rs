//! The boot configuration this process refuses to start without:
//! `oxy_surface_core::config::BootConfig`, and the hosts it answers on
//! (`oxy_host_dispatch::hosts::HostsConfig`).
//!
//! The hosts were a field of `BootConfig`, validated by `BootConfig::init` and
//! installed into the host dispatch's store there, until domain S2-c moved that
//! here so `oxy-surface-core` names no host crate. Every server command that called
//! `BootConfig::init` calls [`init`] instead (`serve`, `worker`, `decision-run`),
//! so the hosts are still validated at boot and installed before anything reads
//! them. A malformed `OXY_API_URL` still refuses the boot, naming the variable,
//! in the same `VAR="value": problem` words.

use std::sync::Arc;

use oxy_authn::token::service::ServiceToken;
use oxy_host_dispatch::hosts::{self, HostsConfig};
use oxy_surface_core::config::{BootConfig, ConfigError};

/// Parse the environment once, refuse a value the process cannot use, keep the
/// configuration, and install the hosts for the host dispatch. The error is the
/// message `BootConfig::init` gave (`VAR="value": problem`).
pub(crate) fn init() -> Result<Arc<BootConfig>, String> {
    let config = BootConfig::init().map_err(|e| e.to_string())?;
    service_tokens(&config).map_err(|e| e.to_string())?;
    hosts::install(validated(hosts::from_env())?);
    install_database_session_timeouts(&config);
    install_lock_sessions(&config)?;
    log_direct_endpoint(&config);
    // The result cache's byte budget: `oxy-workspace-runtime` names nothing of
    // the config module, so the value crosses here. A second caller in one
    // process keeps the first, like the timeouts above.
    oxy_workspace_runtime::result_cache::configure_budget_mb(config.result_cache_max_mb);
    install_airway_ambient_reads(&config)?;
    install_airway_egress(&config)?;
    // The isolation port (`OXY_ISOLATION_BACKEND`): a value this process
    // cannot use refuses the boot rather than leaving isolated work nowhere to
    // run.
    crate::isolation_port::install(&config.isolation)?;
    // The model proxy an isolated agent calls (`OXY_ISOLATION_PROXY_*`).
    crate::isolation_agent::install(&config.isolation_proxy)?;
    // Airway runs for an org with `airway_sandbox` on go through that port
    // (`airway_isolation`); with the flag off they stay in the worker.
    crate::airway_isolation::install(crate::isolation_port::port());
    Ok(config)
}

/// Hand Airway the prefixes the operator lets a source read with the server's
/// own credentials (`OXY_AIRWAY_AMBIENT_READ_PREFIXES`), on every role, before
/// any run: `agentic-airway` cannot read `BootConfig` itself. An entry it
/// cannot use refuses the boot, naming it, rather than admitting less (or more)
/// than the operator wrote.
fn install_airway_ambient_reads(config: &BootConfig) -> Result<(), String> {
    let first =
        agentic_airway::ambient_read::install_extra_prefixes(&config.airway_ambient_read_prefixes)?;
    if !first {
        tracing::debug!("airway ambient-read prefixes were already installed; keeping the first");
    }
    Ok(())
}

/// Hand Airway the hosts and ranges the operator lets a source reach beyond
/// the public internet (`OXY_AIRWAY_EGRESS_ALLOW_HOSTS`), on every role, before
/// any run, as the ambient-read prefixes above. An unusable entry refuses the
/// boot, naming it.
fn install_airway_egress(config: &BootConfig) -> Result<(), String> {
    let first = agentic_airway::egress::install_allowed_hosts(&config.airway_egress_allow_hosts)?;
    if !first {
        tracing::debug!("airway egress allowed hosts were already installed; keeping the first");
    }
    Ok(())
}

/// Hand the control-plane pool the session timeouts the deployment set, before
/// anything opens it. `oxy-platform` cannot read `BootConfig` itself (the two
/// crates sit side by side), so the values cross here.
fn install_database_session_timeouts(config: &BootConfig) {
    let timeouts = session_timeouts(config);
    if !oxy_platform::db::configure_session_timeouts(timeouts) {
        // `init` is called once per server command, so this is a second caller
        // in one process (a test harness, mostly). The pool keeps the first.
        tracing::debug!("database session timeouts were already set; keeping the first");
        return;
    }
    if timeouts != oxy_platform::db::SessionTimeouts::default() {
        tracing::info!(
            idle_in_transaction_secs = config.database.idle_in_transaction_secs,
            statement_secs = config.database.statement_secs,
            "control-plane Postgres sessions open with server-side timeouts"
        );
    }
}

/// Tell `oxy_platform::db::SessionLock` where its sessions connect: the direct
/// endpoint, like `LISTEN`, so a long advisory lock never goes through a
/// transaction-mode pooler that would leave it on a server session of its
/// choosing.
fn install_lock_sessions(config: &BootConfig) -> Result<(), String> {
    let direct = direct_endpoint(config).map_err(|e| e.to_string())?;
    if !oxy_platform::db::configure_lock_sessions(direct) {
        tracing::debug!("advisory-lock sessions were already configured; keeping the first");
    }
    Ok(())
}

/// Where the control-plane sessions that must outlive one transaction connect
/// (`LISTEN`, the migration lock, the long advisory locks): `oxy_platform::db::DirectEndpoint`, built
/// from the deployment's `OXY_DATABASE_DIRECT_*`. Validated here as well as at
/// boot because `oxy migrate` reads the configuration without `init`: a value
/// the boot would refuse is refused there too, never read as "unset".
pub(crate) fn direct_endpoint(
    config: &BootConfig,
) -> Result<oxy_platform::db::DirectEndpoint, oxy_shared::errors::OxyError> {
    let direct = &config.database_direct;
    direct
        .validate()
        .map_err(|e| oxy_shared::errors::OxyError::Database(e.to_string()))?;
    Ok(oxy_platform::db::DirectEndpoint {
        url: direct.url.clone(),
        host: direct.host.clone(),
        port: direct.port(),
    })
}

/// Say where the direct sessions go when it is not the pool's endpoint, so a
/// deployment behind a pooler can see that its listeners are not behind it.
fn log_direct_endpoint(config: &BootConfig) {
    let direct = &config.database_direct;
    if direct.url.is_some() {
        tracing::info!(
            "LISTEN, migration-lock and advisory-lock sessions connect to OXY_DATABASE_DIRECT_URL, not the pool's endpoint"
        );
    } else if let Some(host) = &direct.host {
        tracing::info!(
            host = %host,
            port = direct.port(),
            "LISTEN, migration-lock and advisory-lock sessions connect to OXY_DATABASE_DIRECT_HOST, not the pool's endpoint"
        );
    }
}

fn session_timeouts(config: &BootConfig) -> oxy_platform::db::SessionTimeouts {
    let seconds = |secs: Option<u64>| secs.map(std::time::Duration::from_secs);
    oxy_platform::db::SessionTimeouts {
        idle_in_transaction: seconds(config.database.idle_in_transaction_secs),
        statement: seconds(config.database.statement_secs),
    }
}

/// The services `OXY_SERVICE_TOKENS` configures, or why it cannot be used. The
/// value is never echoed: the error names the variable and the problem. Parsed
/// here since q1 P1 so `oxy-surface-core` names no token parser; `init` runs it so a
/// malformed value still refuses the boot.
pub(crate) fn service_tokens(config: &BootConfig) -> Result<Vec<ServiceToken>, ConfigError> {
    let raw = config.service_tokens.as_deref().unwrap_or_default();
    oxy_authn::token::service::parse(raw).map_err(|problem| ConfigError {
        var: "OXY_SERVICE_TOKENS",
        value: "(not shown)".to_string(),
        problem,
    })
}

/// `hosts`, or why the deployment's hosts cannot be used.
fn validated(hosts: HostsConfig) -> Result<HostsConfig, String> {
    hosts.validate().map_err(|e| e.to_string())?;
    Ok(hosts)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn hosts(pairs: &[(&str, &str)]) -> HostsConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        HostsConfig::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn the_database_timeouts_cross_to_the_pool_as_durations() {
        let map = HashMap::from([
            (
                "OXY_DATABASE_IDLE_IN_TRANSACTION_TIMEOUT_SECS".to_string(),
                "1800".to_string(),
            ),
            (
                "OXY_DATABASE_STATEMENT_TIMEOUT_SECS".to_string(),
                "0".to_string(),
            ),
        ]);
        let timeouts = session_timeouts(&BootConfig::parse(&|name| map.get(name).cloned()));
        assert_eq!(
            timeouts.idle_in_transaction,
            Some(std::time::Duration::from_secs(1800))
        );
        assert_eq!(
            timeouts.statement, None,
            "`0` is no timeout, not a zero one"
        );

        let unset = session_timeouts(&BootConfig::parse(&|_| None));
        assert_eq!(unset, oxy_platform::db::SessionTimeouts::default());
    }

    // `BootConfig::validate`'s service-token assertions, moved with the parse.

    #[test]
    fn a_malformed_service_token_list_refuses_the_boot() {
        let parse = |raw: &str| {
            let map = HashMap::from([("OXY_SERVICE_TOKENS".to_string(), raw.to_string())]);
            service_tokens(&BootConfig::parse(&|name| map.get(name).cloned()))
        };
        let hash = "a".repeat(64);
        let good = format!(r#"[{{"name":"ferret","role":"global_admin","sha256":"{hash}"}}]"#);
        assert_eq!(parse(&good).unwrap().len(), 1);

        for bad in [
            "not json".to_string(),
            good.replace("global_admin", "global_owner"),
            good.replace(&hash, &"A".repeat(64)),
        ] {
            let err = parse(&bad).err().unwrap_or_else(|| panic!("{bad}"));
            assert_eq!(err.var, "OXY_SERVICE_TOKENS");
            assert!(!err.to_string().contains(&hash), "{err}");
        }
    }

    // The two hosts assertions `oxy_surface_core::config`'s tests made while the
    // hosts were a `BootConfig` field (domain S2-c moved them here).

    #[test]
    fn an_empty_environment_has_no_api_url_and_validates() {
        let h = validated(hosts(&[])).expect("an empty environment boots");
        assert_eq!(h.api_url, None);
    }

    #[test]
    fn a_full_environment_derives_the_admin_base() {
        let h = validated(hosts(&[(
            "OXY_API_URL",
            "https://app-dev.oxygen-hq.com/api",
        )]))
        .expect("a well-formed URL boots");
        assert_eq!(
            h.admin_base_url().as_deref(),
            Some("https://app-dev.oxygen-hq.com")
        );
    }

    #[test]
    fn a_malformed_api_url_refuses_the_boot_naming_the_variable() {
        let err = validated(hosts(&[("OXY_API_URL", "not a url")])).unwrap_err();
        assert!(err.starts_with("OXY_API_URL=\"not a url\": "), "{err}");
    }
}
