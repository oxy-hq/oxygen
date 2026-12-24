//! Airhouse's Quack endpoint, as Oxy hands it to a person.
//!
//! Airhouse serves a tenant's lake to DuckDB clients over Quack (DuckDB 2.0's
//! `ATTACH 'quack:host:port'`), read-only, each connection authenticated with
//! a credential's `quack_token`. Oxy mints that credential already; this
//! module adds where the endpoint is and the statement that attaches to it.
//!
//! The endpoint is offered only when both sides have it: the deployment names
//! its port ([`AIRHOUSE_QUACK_PORT_VAR`]), and Airhouse returned a
//! `quack_token` with the credential (an Airhouse that predates the endpoint
//! returns none).

use serde::Serialize;

use crate::admin::EphemeralCredential;
use crate::config::{WireEndpoint, wire_endpoint};

/// The port of Airhouse's Quack endpoint. Unset or empty: this deployment
/// does not offer Quack.
pub const AIRHOUSE_QUACK_PORT_VAR: &str = "AIRHOUSE_QUACK_PORT";

/// The host of Airhouse's Quack endpoint, when it differs from
/// `AIRHOUSE_WIRE_HOST`.
pub const AIRHOUSE_QUACK_HOST_VAR: &str = "AIRHOUSE_QUACK_HOST";

/// The name the attach statement gives the lake in the client's DuckDB.
const ATTACH_ALIAS: &str = "airhouse";

/// Everything a DuckDB client needs to read a workspace's Airhouse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuackAccess {
    pub host: String,
    pub port: u16,
    /// The credential as Quack takes it. As secret as the password.
    pub token: String,
    /// Paste into DuckDB 2.0 or later: installs the extension and attaches
    /// the lake, read-only, as `airhouse`.
    pub attach_sql: String,
}

/// Where this deployment's Quack endpoint is, if it offers one. Read fresh
/// from the environment, as [`crate::config::analytics_wire_endpoint`] is.
pub fn quack_endpoint() -> Option<WireEndpoint> {
    endpoint_from(
        std::env::var(AIRHOUSE_QUACK_HOST_VAR).ok(),
        std::env::var(AIRHOUSE_QUACK_PORT_VAR).ok(),
        wire_endpoint().map(|e| e.host),
    )
}

/// The Quack endpoint from the two variables and the wire host. A port is
/// what turns it on; a port that is not one turns it off, with a warning,
/// since a guessed port would hand people a statement that cannot connect.
fn endpoint_from(
    host: Option<String>,
    port: Option<String>,
    wire_host: Option<String>,
) -> Option<WireEndpoint> {
    let port = port
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())?;
    let Ok(port) = port.parse::<u16>() else {
        tracing::warn!(
            "{AIRHOUSE_QUACK_PORT_VAR} value {port:?} is not a valid port number; \
             the Quack endpoint is not offered"
        );
        return None;
    };
    let host = host
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .or(wire_host)?;
    Some(WireEndpoint { host, port })
}

/// What a person runs in DuckDB to attach the lake.
///
/// DuckDB speaks plain HTTP to `localhost` and HTTPS to every other host, so
/// the statement is the same for a laptop and a deployment.
fn attach_sql(endpoint: &WireEndpoint, token: &str) -> String {
    let literal = |text: &str| text.replace('\'', "''");
    format!(
        "INSTALL quack; LOAD quack;\n\
         ATTACH 'quack:{host}:{port}' AS {ATTACH_ALIAS} (TYPE quack, TOKEN '{token}');",
        host = literal(&endpoint.host),
        port = endpoint.port,
        token = literal(token),
    )
}

/// Quack access for a freshly minted credential: `None` when the deployment
/// names no Quack port, or the Airhouse behind it returned no token.
pub fn quack_access(credential: &EphemeralCredential) -> Option<QuackAccess> {
    access_at(quack_endpoint(), credential.quack_token.as_deref())
}

fn access_at(endpoint: Option<WireEndpoint>, token: Option<&str>) -> Option<QuackAccess> {
    let endpoint = endpoint?;
    let token = token.filter(|t| !t.is_empty())?;
    Some(QuackAccess {
        attach_sql: attach_sql(&endpoint, token),
        host: endpoint.host,
        port: endpoint.port,
        token: token.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    fn at(host: &str, port: u16) -> WireEndpoint {
        WireEndpoint {
            host: host.to_string(),
            port,
        }
    }

    fn parts(endpoint: Option<WireEndpoint>) -> Option<(String, u16)> {
        endpoint.map(|e| (e.host, e.port))
    }

    #[test]
    fn a_port_turns_the_endpoint_on_at_the_wire_host() {
        assert_eq!(
            parts(endpoint_from(None, some("9494"), some("airhouse.example"))),
            Some(("airhouse.example".to_string(), 9494))
        );
        assert_eq!(
            parts(endpoint_from(some(" "), some(" 9494 "), some("wire"))),
            Some(("wire".to_string(), 9494)),
            "an empty host is no host"
        );
    }

    #[test]
    fn its_own_host_wins_over_the_wire_host() {
        assert_eq!(
            parts(endpoint_from(
                some("quack.example"),
                some("443"),
                some("wire")
            )),
            Some(("quack.example".to_string(), 443))
        );
        assert_eq!(
            parts(endpoint_from(some("quack.example"), some("443"), None)),
            Some(("quack.example".to_string(), 443)),
            "and needs no wire host"
        );
    }

    #[test]
    fn without_a_usable_port_there_is_no_endpoint() {
        for port in [
            None,
            some(""),
            some("  "),
            some("quack"),
            some("70000"),
            some("-1"),
        ] {
            assert!(
                endpoint_from(some("quack.example"), port.clone(), some("wire")).is_none(),
                "{port:?}"
            );
        }
        assert!(
            endpoint_from(None, some("9494"), None).is_none(),
            "a port with no host anywhere"
        );
    }

    #[test]
    fn the_statement_attaches_the_lake_with_the_token() {
        assert_eq!(
            attach_sql(&at("localhost", 9494), "ahq1.YWNtZQ"),
            "INSTALL quack; LOAD quack;\n\
             ATTACH 'quack:localhost:9494' AS airhouse (TYPE quack, TOKEN 'ahq1.YWNtZQ');"
        );
    }

    #[test]
    fn a_quote_cannot_end_a_literal_early() {
        let sql = attach_sql(&at("ho'st", 1), "to'ken");
        assert!(sql.contains("'quack:ho''st:1'"), "{sql}");
        assert!(sql.contains("TOKEN 'to''ken'"), "{sql}");
    }

    #[test]
    fn access_needs_both_an_endpoint_and_a_token() {
        assert_eq!(access_at(None, Some("ahq1.x")), None);
        assert_eq!(access_at(Some(at("h", 1)), None), None);
        assert_eq!(access_at(Some(at("h", 1)), Some("")), None);
        let access = access_at(Some(at("h", 1)), Some("ahq1.x")).expect("both present");
        assert_eq!(
            (access.host.as_str(), access.port, access.token.as_str()),
            ("h", 1, "ahq1.x")
        );
        assert!(access.attach_sql.contains("'quack:h:1'"));
        assert!(access.attach_sql.contains("TOKEN 'ahq1.x'"));
    }
}
