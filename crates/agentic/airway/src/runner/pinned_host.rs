//! The destination DSN an isolated runner is handed, with its host pinned to
//! an address.
//!
//! A DSN names the Airhouse by its cluster DNS name
//! (`airhouse-dev-haproxy.airhouse-dev.svc.cluster.local`), which the
//! environment cannot resolve: its guest firewall leaves only the VPC resolver
//! open, and that answers public and VPC names, not the cluster's. The worker
//! can resolve it, so it adds `hostaddr=<ip>` to the DSN: the driver dials the
//! address and keeps the host name for TLS and SNI. The address is the one the
//! `public+airhouse` template's firewall allows, so nothing else is reachable
//! through it.

use std::net::IpAddr;
use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use url::Url;

use crate::CredentialProvider;

/// A [`CredentialProvider`] whose DSNs carry `hostaddr`.
pub(crate) struct PinnedHost(pub(crate) Arc<dyn CredentialProvider>);

#[async_trait]
impl CredentialProvider for PinnedHost {
    async fn connection_string(&self) -> Result<String, String> {
        let dsn = self.0.connection_string().await?;
        let Some((host, port)) = host_to_resolve(&dsn)? else {
            return Ok(dsn);
        };
        let addrs = tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|e| format!("the destination host {host:?} did not resolve: {e}"))?;
        // IPv4 first: the guest firewall's endpoint is an IPv4 address.
        let mut addrs: Vec<IpAddr> = addrs.map(|a| a.ip()).collect();
        addrs.sort_by_key(IpAddr::is_ipv6);
        let ip = addrs
            .first()
            .ok_or_else(|| format!("the destination host {host:?} resolved to nothing"))?;
        pin(&dsn, *ip)
    }
}

/// The host and port to resolve, or `None` when the DSN already dials an
/// address (an IP literal, or a `hostaddr` of its own).
fn host_to_resolve(dsn: &str) -> Result<Option<(String, u16)>, String> {
    let url = Url::parse(dsn).map_err(|_| "the destination DSN is not a URL".to_string())?;
    if url.query_pairs().any(|(k, _)| k == "hostaddr") {
        return Ok(None);
    }
    let Some(host) = url.host_str() else {
        return Err("the destination DSN names no host".to_string());
    };
    if IpAddr::from_str(host.trim_matches(['[', ']'])).is_ok() {
        return Ok(None);
    }
    Ok(Some((host.to_string(), url.port().unwrap_or(5432))))
}

/// `dsn` with `hostaddr=<ip>` added.
pub(crate) fn pin(dsn: &str, ip: IpAddr) -> Result<String, String> {
    let mut url = Url::parse(dsn).map_err(|_| "the destination DSN is not a URL".to_string())?;
    url.query_pairs_mut()
        .append_pair("hostaddr", &ip.to_string());
    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static str);

    #[async_trait]
    impl CredentialProvider for Fixed {
        async fn connection_string(&self) -> Result<String, String> {
            Ok(self.0.to_string())
        }
    }

    #[test]
    fn a_pinned_dsn_dials_the_address_and_keeps_the_name_for_tls() {
        let ip: IpAddr = "172.20.213.66".parse().unwrap();
        let dsn = pin(
            "postgresql://u%40x:p%2Fw@airhouse-dev-haproxy.airhouse-dev.svc.cluster.local:5445/db",
            ip,
        )
        .unwrap();
        let config = tokio_postgres::Config::from_str(&dsn).expect("the driver reads it");
        assert_eq!(config.get_hostaddrs(), [ip]);
        assert_eq!(
            config.get_hosts(),
            [tokio_postgres::config::Host::Tcp(
                "airhouse-dev-haproxy.airhouse-dev.svc.cluster.local".into()
            )]
        );
        assert_eq!(config.get_ports(), [5445]);
        assert_eq!(config.get_user(), Some("u@x"));
        assert_eq!(config.get_password(), Some(&b"p/w"[..]));
        assert_eq!(config.get_dbname(), Some("db"));
    }

    #[tokio::test]
    async fn a_name_is_pinned_and_an_address_is_left_alone() {
        let named = PinnedHost(Arc::new(Fixed("postgresql://u:p@localhost:5445/db")));
        let dsn = named.connection_string().await.unwrap();
        let config = tokio_postgres::Config::from_str(&dsn).unwrap();
        assert_eq!(config.get_hostaddrs().len(), 1, "{dsn}");
        assert!(config.get_hostaddrs()[0].is_loopback());

        for literal in [
            "postgresql://u:p@10.1.2.3:5445/db",
            "postgresql://u:p@[2001:db8::1]:5445/db",
            "postgresql://u:p@name:5445/db?hostaddr=10.1.2.3",
        ] {
            let got = PinnedHost(Arc::new(Fixed(literal)))
                .connection_string()
                .await
                .unwrap();
            assert_eq!(got, literal);
        }
    }

    #[tokio::test]
    async fn a_name_that_does_not_resolve_is_an_error_not_an_unpinned_dsn() {
        let got = PinnedHost(Arc::new(Fixed(
            "postgresql://u:p@no-such-host.invalid:5445/db",
        )))
        .connection_string()
        .await;
        assert!(got.unwrap_err().contains("did not resolve"));
    }
}
