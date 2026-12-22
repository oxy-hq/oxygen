//! The hosts and zones a deployment answers on, and what derives from them.
//!
//! The value only: [`HostsConfig::parse`] takes a variable reader, so this
//! kernel module reads no environment. Loading it (`from_env`, the boot-time
//! `install` and the ambient `current`) stays in `oxy-host-dispatch::hosts`.

/// A value the deployment set that the hosts cannot use. The same fields and
/// the same `VAR="value": problem` message as `oxy_surface_core::config::ConfigError`,
/// so the boot error (`oxy-server`'s `boot_config`, which validates the hosts
/// beside `BootConfig::init`) names the variable exactly as before.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{var}={value:?}: {problem}")]
pub struct InvalidHosts {
    pub var: &'static str,
    pub value: String,
    pub problem: String,
}

/// Normalise a zone: trim, drop leading and trailing dots, lower-case; `None`
/// when nothing is left.
fn zone(raw: Option<String>) -> Option<String> {
    let z = raw?;
    let z = z.trim().trim_start_matches('.').trim_end_matches('.');
    (!z.is_empty()).then(|| z.to_ascii_lowercase())
}

/// A value, trimmed; `None` when nothing is left.
fn trimmed(raw: Option<String>) -> Option<String> {
    let v = raw?;
    let v = v.trim();
    (!v.is_empty()).then(|| v.to_string())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostsConfig {
    /// `OXY_API_URL`, as set: the admin host's public API URL
    /// (`https://app-dev.oxygen-hq.com/api`). Everything below derives from it
    /// when its own variable is unset.
    pub api_url: Option<String>,
    /// `OXY_ORG_SUBDOMAIN_ZONE`, normalised. Required on non-prod, where the apex
    /// wildcard cannot be shared across environments.
    pub explicit_org_zone: Option<String>,
    /// `OXY_CUSTOM_APPS_ZONE`, normalised.
    pub explicit_custom_apps_zone: Option<String>,
    /// `OXY_RESERVED_SUBDOMAINS`: extra labels (trimmed, lower-cased, non-empty)
    /// that may never be an org subdomain, on top of the built-in list.
    pub reserved_subdomains: Vec<String>,
    /// `OXY_CUSTOM_DOMAIN_TARGET`: the CNAME target customers point a custom
    /// domain at (the TLS edge), trimmed, lower-cased, trailing dot dropped.
    pub custom_domain_target: Option<String>,
    /// `OXY_SESSION_COOKIE_DOMAIN`, as set: the parent domain session cookies are
    /// scoped to. Consumers trim it; the auth code reads the variable in more
    /// shapes than one and is not migrated yet.
    pub session_cookie_domain: Option<String>,
    /// `OXY_MAIL_IN_DOMAIN`, normalised: the domain inbound mail is received on
    /// (`<org>--<app>@<domain>`, `hosts::mail_address`). `None` means no app has
    /// an address; a staff test delivery still works.
    pub mail_in_domain: Option<String>,
    /// `OXY_MAIL_IN_QUEUE_URL`, trimmed: the SQS queue SES's notices arrive on.
    /// The queue reader runs only when this, `mail_in_bucket` and
    /// `mail_in_domain` are all set.
    pub mail_in_queue_url: Option<String>,
    /// `OXY_MAIL_IN_BUCKET`, trimmed: the one bucket the reader reads raw
    /// messages from, whatever a notice names.
    pub mail_in_bucket: Option<String>,
}

impl HostsConfig {
    /// Parse the hosts from `var`, leniently: an unset or malformed variable
    /// derives no zone. `oxy_host_dispatch::hosts::from_env` passes the process
    /// environment.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            api_url: var("OXY_API_URL"),
            explicit_org_zone: zone(var("OXY_ORG_SUBDOMAIN_ZONE")),
            explicit_custom_apps_zone: zone(var("OXY_CUSTOM_APPS_ZONE")),
            reserved_subdomains: var("OXY_RESERVED_SUBDOMAINS")
                .map(|extra| {
                    extra
                        .split(',')
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
            custom_domain_target: var("OXY_CUSTOM_DOMAIN_TARGET").and_then(|raw| {
                let target = raw.trim().trim_end_matches('.').to_ascii_lowercase();
                (!target.is_empty()).then_some(target)
            }),
            session_cookie_domain: var("OXY_SESSION_COOKIE_DOMAIN"),
            mail_in_domain: zone(var("OXY_MAIL_IN_DOMAIN")),
            mail_in_queue_url: trimmed(var("OXY_MAIL_IN_QUEUE_URL")),
            mail_in_bucket: trimmed(var("OXY_MAIL_IN_BUCKET")),
        }
    }

    /// `OXY_API_URL` must be a URL with a host when it is set at all.
    pub fn validate(&self) -> Result<(), InvalidHosts> {
        match &self.api_url {
            Some(raw) if self.api_url_parsed().is_none() => Err(InvalidHosts {
                var: "OXY_API_URL",
                value: raw.clone(),
                problem: "expected an absolute URL with a host, like \
                          https://app-dev.oxygen-hq.com/api"
                    .to_string(),
            }),
            _ => Ok(()),
        }
    }

    /// `OXY_API_URL` parsed, when it is set and parses to a URL with a host.
    pub fn api_url_parsed(&self) -> Option<url::Url> {
        let parsed: url::Url = self.api_url.as_deref()?.parse().ok()?;
        parsed.host_str()?;
        Some(parsed)
    }

    /// The admin host's first label and the rest (`app-dev`, `oxygen-hq.com`).
    fn admin_host_split(&self) -> Option<(String, String)> {
        let parsed = self.api_url_parsed()?;
        let host = parsed.host_str()?;
        let (first, rest) = host.split_once('.')?;
        Some((first.to_string(), rest.to_string()))
    }

    /// The DNS zone bare org subdomains live under.
    ///
    /// The explicit zone wins. Otherwise the admin host's parent, but **only**
    /// when its first label is exactly `app` (prod apex: `app.oxygen-hq.com` →
    /// `oxygen-hq.com`). An `app-<env>` or custom host derives nothing, to keep
    /// the apex wildcard from colliding across environments; those set the
    /// variable.
    pub fn org_subdomain_zone(&self) -> Option<String> {
        if let Some(z) = &self.explicit_org_zone {
            return Some(z.clone());
        }
        let (first, rest) = self.admin_host_split()?;
        (first == "app").then(|| rest.to_ascii_lowercase())
    }

    /// The DNS zone custom-app subdomains live under: the explicit zone, else
    /// `app{-env}.<rest>` → `customer-apps{-env}.<rest>` from the admin host,
    /// else `customer-apps.` under the org zone (dev's `aip.dev.oxy.tech` sets
    /// `OXY_ORG_SUBDOMAIN_ZONE=dev.oxy.tech`, so its apps live under
    /// `customer-apps.dev.oxy.tech`).
    pub fn custom_apps_zone(&self) -> Option<String> {
        if let Some(z) = &self.explicit_custom_apps_zone {
            return Some(z.clone());
        }
        if let Some((first, rest)) = self.admin_host_split()
            && let Some(env_suffix) = first.strip_prefix("app")
        {
            return Some(format!("customer-apps{env_suffix}.{rest}"));
        }
        let org_zone = self.org_subdomain_zone()?;
        Some(format!("customer-apps.{org_zone}"))
    }

    /// Absolute base URL of the admin host, `https://app-staging.oxygen-hq.com`,
    /// with the port when the URL carries one. `None` when `OXY_API_URL` is
    /// unset or malformed.
    pub fn admin_base_url(&self) -> Option<String> {
        let parsed = self.api_url_parsed()?;
        let scheme = parsed.scheme();
        let host = parsed.host_str()?;
        match parsed.port() {
            Some(port) => Some(format!("{scheme}://{host}:{port}")),
            None => Some(format!("{scheme}://{host}")),
        }
    }

    /// The first DNS label of the canonical product host this fleet serves,
    /// from the admin host (`app.oxygen-hq.com` → `app`). After the `app→aip`
    /// rename this follows config (→ `aip`), so the pass-through host tracks
    /// the rename with no code change.
    pub fn app_host_label(&self) -> Option<String> {
        let parsed = self.api_url_parsed()?;
        let first = parsed.host_str()?.split('.').next()?;
        Some(first.to_ascii_lowercase())
    }

    /// Every zone this deployment answers for itself: the platform apexes, the
    /// session-cookie zone, the org-subdomain zone, the custom-apps zone and the
    /// admin host's parent. A custom domain may sit in none of them.
    pub fn platform_zones(&self) -> Vec<String> {
        let mut zones: Vec<String> = super::custom_domain::PLATFORM_APEXES
            .iter()
            .map(|z| z.to_string())
            .collect();
        let mut push = |z: Option<String>| {
            if let Some(z) = z {
                let z = z.trim().trim_matches('.').to_ascii_lowercase();
                if z.contains('.') && !zones.contains(&z) {
                    zones.push(z);
                }
            }
        };
        push(self.session_cookie_domain.clone());
        push(self.org_subdomain_zone());
        push(self.custom_apps_zone());
        if let Some(admin) = self
            .api_url_parsed()
            .and_then(|u| u.host_str().map(str::to_string))
        {
            push(admin.split_once('.').map(|(_, parent)| parent.to_string()));
            push(Some(admin));
        }
        zones
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
