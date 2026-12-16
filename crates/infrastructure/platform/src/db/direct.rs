//! The direct endpoint: where the control-plane sessions that must outlive one
//! transaction connect, when that is not where the pool connects.
//!
//! A transaction-mode pooler hands each transaction a server session of its
//! choosing. That is all the pool needs, and it takes away what needs one
//! session for longer:
//!
//! * **`LISTEN`.** A notification goes to the session that listened, which the
//!   pooler has since given to someone else. All four listeners (the task
//!   router's, chat delivery's, the custom-app tail's and the function read
//!   plane's) connect through [`super::listener_factory`].
//! * **The migration run's session advisory lock** (`oxy migrate`), taken and
//!   released on one held connection, and the migration sessions' startup
//!   options (`lock_timeout`, and the `SET` around `CREATE INDEX
//!   CONCURRENTLY`). All of them run on [`super::open_migration_pool`].
//! * **The long-held advisory locks** ([`super::SessionLock`]): a sandbox's,
//!   an Airhouse apply's, an overlay copy's. Session-level so that no
//!   transaction sits idle while their work runs elsewhere.
//!
//! Every other control-plane advisory lock is transaction-scoped
//! (`pg_advisory_xact_lock`), which a pooler keeps.
//!
//! With an endpoint here, those sessions connect to it and the pool's own
//! endpoint (`OXY_DATABASE_URL`, or `OXY_DATABASE_HOST` with IAM) can be the
//! pooler. Unset, they connect where the pool does, as they always have.
//!
//! The values come from `oxy_surface_core::config::DatabaseDirectConfig`,
//! which reads and validates the variables; `oxy-server` passes them in. This
//! module checks them against the auth mode, which only it reads.

use oxy_shared::errors::OxyError;
use sqlx::postgres::PgConnectOptions;

use super::auth_mode::{DatabaseAuthMode, IamConfig};
use super::client::build_pg_connect_options;
use super::iam::generate_auth_token;

/// The direct endpoint as configured. Default: none, the pool's endpoint.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DirectEndpoint {
    /// `OXY_DATABASE_DIRECT_URL`, for password auth. Holds a credential.
    pub url: Option<String>,
    /// `OXY_DATABASE_DIRECT_HOST`, for IAM auth.
    pub host: Option<String>,
    /// `OXY_DATABASE_DIRECT_PORT`; the pool's port when `None`.
    pub port: Option<u16>,
}

impl std::fmt::Debug for DirectEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectEndpoint")
            .field("url", &self.url.as_ref().map(|_| "(not shown)"))
            .field("host", &self.host)
            .field("port", &self.port)
            .finish()
    }
}

/// Where a direct session connects, once checked against the auth mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Direct {
    /// Where the pool connects.
    Pool,
    /// This DSN (password auth).
    Url(String),
    /// This host and port, with a token minted for them (IAM auth).
    Host { host: String, port: Option<u16> },
}

impl DirectEndpoint {
    /// Whether any direct endpoint is set.
    pub fn is_set(&self) -> bool {
        self.url.is_some() || self.host.is_some()
    }

    /// Where a direct session connects under `mode`. Refuses an endpoint
    /// written for the other mode rather than ignoring it: ignored, the
    /// sessions would connect to the pool's endpoint, which behind a pooler
    /// loses every notification and the migration lock with it.
    pub(crate) fn resolve(&self, mode: DatabaseAuthMode) -> Result<Direct, OxyError> {
        if self.port.is_some() && self.host.is_none() {
            return Err(OxyError::Database(
                "OXY_DATABASE_DIRECT_PORT is set without OXY_DATABASE_DIRECT_HOST".to_string(),
            ));
        }
        match (mode, &self.url, &self.host) {
            (_, None, None) => Ok(Direct::Pool),
            (_, Some(_), Some(_)) => Err(OxyError::Database(
                "set one direct endpoint: OXY_DATABASE_DIRECT_URL in password mode, \
                 OXY_DATABASE_DIRECT_HOST in iam mode"
                    .to_string(),
            )),
            (DatabaseAuthMode::Password, Some(url), None) => Ok(Direct::Url(url.clone())),
            (DatabaseAuthMode::Iam, None, Some(host)) => Ok(Direct::Host {
                host: host.clone(),
                port: self.port,
            }),
            (DatabaseAuthMode::Password, None, Some(_)) => Err(OxyError::Database(
                "OXY_DATABASE_DIRECT_HOST is for OXY_DATABASE_AUTH_MODE=iam; with password \
                 auth set OXY_DATABASE_DIRECT_URL"
                    .to_string(),
            )),
            (DatabaseAuthMode::Iam, Some(_), None) => Err(OxyError::Database(
                "OXY_DATABASE_DIRECT_URL is for password auth; with OXY_DATABASE_AUTH_MODE=iam \
                 set OXY_DATABASE_DIRECT_HOST (and OXY_DATABASE_DIRECT_PORT if it differs)"
                    .to_string(),
            )),
        }
    }
}

/// Where a session that must outlive one transaction connects under `direct`:
/// `None` when that is where the pool connects (no endpoint set), else that
/// endpoint's options. An IAM endpoint gets a token minted for its own host,
/// since a token is signed for one host and port. The error is an endpoint
/// this process cannot use, or a token it could not mint for one.
pub(crate) async fn direct_connect_options(
    direct: &DirectEndpoint,
) -> Result<Option<PgConnectOptions>, OxyError> {
    let mode = DatabaseAuthMode::from_env()?;
    match direct.resolve(mode)? {
        Direct::Pool => Ok(None),
        Direct::Url(url) => url.parse::<PgConnectOptions>().map(Some).map_err(|e| {
            OxyError::Database(format!("OXY_DATABASE_DIRECT_URL is not a usable DSN: {e}"))
        }),
        Direct::Host { host, port } => {
            let config = iam_at(&IamConfig::from_env()?, &host, port);
            let token = generate_auth_token(&config).await?;
            Ok(Some(build_pg_connect_options(&config, &token)))
        }
    }
}

/// `pool`'s IAM settings, pointed at the direct `host` and `port` (the pool's
/// port when `None`). Database, user, region and TLS stay the pool's.
pub(crate) fn iam_at(pool: &IamConfig, host: &str, port: Option<u16>) -> IamConfig {
    IamConfig {
        host: host.to_string(),
        port: port.unwrap_or(pool.port),
        ..pool.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::super::auth_mode::SslMode;
    use super::*;

    fn url(u: &str) -> DirectEndpoint {
        DirectEndpoint {
            url: Some(u.to_string()),
            ..Default::default()
        }
    }

    fn host(h: &str, port: Option<u16>) -> DirectEndpoint {
        DirectEndpoint {
            host: Some(h.to_string()),
            port,
            ..Default::default()
        }
    }

    /// Unset is where the pool connects, in either mode: no deployment changes
    /// until it sets an endpoint.
    #[test]
    fn unset_is_the_pool_in_either_mode() {
        let none = DirectEndpoint::default();
        assert!(!none.is_set());
        for mode in [DatabaseAuthMode::Password, DatabaseAuthMode::Iam] {
            assert_eq!(none.resolve(mode).unwrap(), Direct::Pool);
        }
    }

    #[test]
    fn each_mode_takes_its_own_endpoint() {
        assert_eq!(
            url("postgres://direct/oxy")
                .resolve(DatabaseAuthMode::Password)
                .unwrap(),
            Direct::Url("postgres://direct/oxy".into())
        );
        assert_eq!(
            host("db.instance", Some(5433))
                .resolve(DatabaseAuthMode::Iam)
                .unwrap(),
            Direct::Host {
                host: "db.instance".into(),
                port: Some(5433)
            }
        );
    }

    /// An endpoint for the other mode is refused, never ignored: ignored, the
    /// direct sessions would go through the pooler.
    #[test]
    fn an_endpoint_for_the_other_mode_is_refused() {
        assert!(
            url("postgres://direct/oxy")
                .resolve(DatabaseAuthMode::Iam)
                .is_err()
        );
        assert!(
            host("db.instance", None)
                .resolve(DatabaseAuthMode::Password)
                .is_err()
        );
        let both = DirectEndpoint {
            url: Some("postgres://direct/oxy".into()),
            host: Some("db.instance".into()),
            port: None,
        };
        assert!(both.resolve(DatabaseAuthMode::Password).is_err());
        let port_only = DirectEndpoint {
            port: Some(5432),
            ..Default::default()
        };
        assert!(port_only.resolve(DatabaseAuthMode::Iam).is_err());
    }

    #[test]
    fn iam_at_moves_only_host_and_port() {
        let pool = IamConfig {
            host: "proxy.example".into(),
            port: 5432,
            database: "oxy".into(),
            user: "oxy_app".into(),
            region: "us-west-2".into(),
            ssl_mode: SslMode::VerifyFull,
        };
        let direct = iam_at(&pool, "instance.example", None);
        assert_eq!(direct.host, "instance.example");
        assert_eq!(direct.port, 5432, "the pool's port when none is set");
        assert_eq!(direct.database, "oxy");
        assert_eq!(direct.user, "oxy_app");
        assert_eq!(direct.region, "us-west-2");
        assert_eq!(direct.ssl_mode, SslMode::VerifyFull);
        assert_eq!(iam_at(&pool, "instance.example", Some(6000)).port, 6000);
    }

    #[test]
    fn the_url_is_never_shown() {
        let d = url("postgres://u:hunter2@direct/oxy");
        assert!(!format!("{d:?}").contains("hunter2"));
    }
}
