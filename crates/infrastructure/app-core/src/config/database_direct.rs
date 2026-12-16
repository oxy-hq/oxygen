//! Where the control-plane sessions that must outlive one transaction connect,
//! when that is not where the pool connects.
//!
//! A transaction-mode pooler (PgBouncer, RDS Proxy) hands each transaction a
//! server session of its choosing, so it takes away what needs one session for
//! longer: `LISTEN` (the task router's, chat delivery's, the custom-app tail's
//! and the function read plane's), the migration run's session-level advisory
//! lock, the migration sessions' startup options, and the session-level locks
//! held across work on another store (`oxy_platform::db::SessionLock`). Those connect here, and
//! the pool, whose work is one transaction at a time, can go through a pooler.
//! `internal-docs/scalability.md`, "Connections, and why there is no pooler".
//!
//! Unset, they connect where the pool does, as they always have. One knob per
//! auth mode, because the two modes name an endpoint differently:
//!
//! * `OXY_DATABASE_DIRECT_URL`, a DSN, with `OXY_DATABASE_AUTH_MODE=password`.
//! * `OXY_DATABASE_DIRECT_HOST`, and `OXY_DATABASE_DIRECT_PORT` when it differs
//!   from `OXY_DATABASE_PORT`, with `OXY_DATABASE_AUTH_MODE=iam`. A host rather
//!   than a URL because an RDS IAM token is signed for one host and port: the
//!   direct sessions mint their own for this one.
//!
//! The values cross to `oxy_platform::db` as plain strings, like the session
//! timeouts beside them ([`super::database`]); it checks them against the auth
//! mode, which it reads and this module does not.

use super::ConfigError;

/// The direct endpoint as the deployment set it. Blank is unset.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DatabaseDirectConfig {
    /// `OXY_DATABASE_DIRECT_URL`. Holds a credential, so it is never printed.
    pub url: Option<String>,
    /// `OXY_DATABASE_DIRECT_HOST`.
    pub host: Option<String>,
    /// `OXY_DATABASE_DIRECT_PORT`, as written; [`Self::port`] reads it.
    pub port_raw: Option<String>,
}

impl std::fmt::Debug for DatabaseDirectConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseDirectConfig")
            .field("url", &self.url.as_ref().map(|_| "(not shown)"))
            .field("host", &self.host)
            .field("port_raw", &self.port_raw)
            .finish()
    }
}

impl DatabaseDirectConfig {
    /// Parse from `var`, a lookup over variable names. Lenient; see
    /// [`Self::validate`].
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| {
            var(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self {
            url: set("OXY_DATABASE_DIRECT_URL"),
            host: set("OXY_DATABASE_DIRECT_HOST"),
            port_raw: set("OXY_DATABASE_DIRECT_PORT"),
        }
    }

    /// `OXY_DATABASE_DIRECT_PORT` as a port, when it is one.
    pub fn port(&self) -> Option<u16> {
        self.port_raw.as_deref().and_then(|p| p.parse().ok())
    }

    /// The first value that cannot be used. Each refusal is one a lenient
    /// reading would have turned into a quiet fallback to the pool's endpoint,
    /// which behind a pooler loses every notification.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(url) = &self.url {
            if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
                return Err(ConfigError {
                    var: "OXY_DATABASE_DIRECT_URL",
                    value: "(not shown)".to_string(),
                    problem: "must be a PostgreSQL DSN (postgres:// or postgresql://)".to_string(),
                });
            }
            if self.host.is_some() {
                return Err(ConfigError {
                    var: "OXY_DATABASE_DIRECT_HOST",
                    value: self.host.clone().unwrap_or_default(),
                    problem: "set one direct endpoint: OXY_DATABASE_DIRECT_URL in password \
                              mode, OXY_DATABASE_DIRECT_HOST in iam mode"
                        .to_string(),
                });
            }
        }
        if let Some(raw) = &self.port_raw {
            if self.host.is_none() {
                return Err(ConfigError {
                    var: "OXY_DATABASE_DIRECT_PORT",
                    value: raw.clone(),
                    problem: "is the port of OXY_DATABASE_DIRECT_HOST, which is not set"
                        .to_string(),
                });
            }
            if self.port().is_none_or(|p| p == 0) {
                return Err(ConfigError {
                    var: "OXY_DATABASE_DIRECT_PORT",
                    value: raw.clone(),
                    problem: "must be a port number".to_string(),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> DatabaseDirectConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        DatabaseDirectConfig::parse(&|name| map.get(name).cloned())
    }

    /// Unset, the direct sessions connect where the pool does: today's
    /// behaviour, and valid.
    #[test]
    fn unset_is_the_pools_endpoint() {
        let cfg = parse(&[
            ("OXY_DATABASE_DIRECT_URL", "  "),
            ("OXY_DATABASE_DIRECT_HOST", ""),
        ]);
        assert_eq!(cfg, DatabaseDirectConfig::default());
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn each_mode_s_endpoint_is_accepted_alone() {
        let url = parse(&[("OXY_DATABASE_DIRECT_URL", "postgresql://u:p@db:5432/oxy")]);
        assert!(url.validate().is_ok());
        let host = parse(&[
            ("OXY_DATABASE_DIRECT_HOST", "db.internal"),
            ("OXY_DATABASE_DIRECT_PORT", "6543"),
        ]);
        assert!(host.validate().is_ok());
        assert_eq!(host.port(), Some(6543));
    }

    #[test]
    fn a_value_that_would_quietly_fall_back_is_refused() {
        let cases: &[(&[(&str, &str)], &str)] = &[
            (
                &[("OXY_DATABASE_DIRECT_URL", "db:5432")],
                "OXY_DATABASE_DIRECT_URL",
            ),
            (
                &[
                    ("OXY_DATABASE_DIRECT_URL", "postgres://db/oxy"),
                    ("OXY_DATABASE_DIRECT_HOST", "db"),
                ],
                "OXY_DATABASE_DIRECT_HOST",
            ),
            (
                &[("OXY_DATABASE_DIRECT_PORT", "5432")],
                "OXY_DATABASE_DIRECT_PORT",
            ),
            (
                &[
                    ("OXY_DATABASE_DIRECT_HOST", "db"),
                    ("OXY_DATABASE_DIRECT_PORT", "54x"),
                ],
                "OXY_DATABASE_DIRECT_PORT",
            ),
            (
                &[
                    ("OXY_DATABASE_DIRECT_HOST", "db"),
                    ("OXY_DATABASE_DIRECT_PORT", "0"),
                ],
                "OXY_DATABASE_DIRECT_PORT",
            ),
        ];
        for (pairs, var) in cases {
            let err = parse(pairs).validate().expect_err(var);
            assert_eq!(err.var, *var, "{pairs:?}");
        }
    }

    /// The URL carries a password: neither the config's `Debug` (which a
    /// `BootConfig` dump prints) nor a refusal shows it.
    #[test]
    fn the_url_is_never_shown() {
        let secret = "postgres://u:hunter2@db/oxy";
        let cfg = parse(&[("OXY_DATABASE_DIRECT_URL", secret)]);
        assert!(!format!("{cfg:?}").contains("hunter2"));
        let bad = parse(&[("OXY_DATABASE_DIRECT_URL", "mysql://u:hunter2@db")]);
        let err = bad.validate().unwrap_err();
        assert!(!err.value.contains("hunter2"));
    }
}
