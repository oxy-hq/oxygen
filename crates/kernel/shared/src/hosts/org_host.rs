//! Bare org subdomains, `<org>.<zone>`: which first labels can never be one,
//! and the label a `Host` names in the deployment's org zone. Each takes the
//! [`HostsConfig`] the zone and the operator's reserved labels come from. The
//! middleware, its lookup and the zero-argument wrappers are
//! `oxy_host_dispatch::org_host_dispatch`'s.

use super::HostsConfig;

/// First labels that must never resolve to an org subdomain — infra hosts,
/// the product/admin host, and the customer-apps zone. Used in two places: the
/// dispatch path (only the *product* host serves through; every other reserved
/// label bounces to the app host) and the org-subdomain enable guard (block a
/// slug from squatting an infra label).
const RESERVED_SUBDOMAINS: &[&str] = &[
    "app", "aip", "www", "api", "auth", "admin", "docs", "static", "assets", "cdn", "mail",
    "status", "login", "signup", "help", "support", "blog", "mx", "ns",
    // Production's mail-in domain, `in.oxygen-hq.com`: its MX record takes it out of the wildcard.
    "in",
];

/// True when `label` is reserved and must not be treated as an org
/// subdomain. Covers the constant list, the `app-<env>` admin hosts, the
/// `customer-apps[-env]` zone, and the operator's `OXY_RESERVED_SUBDOMAINS`
/// ([`HostsConfig::reserved_subdomains`]).
pub fn is_reserved_label(label: &str, hosts: &HostsConfig) -> bool {
    let l = label.trim().to_ascii_lowercase();
    if l.is_empty() {
        return true;
    }
    if RESERVED_SUBDOMAINS.contains(&l.as_str()) {
        return true;
    }
    // Admin hosts (`app-dev`, `app-staging`, …) and the customer-apps zone.
    if l.starts_with("app-") || l == "customer-apps" || l.starts_with("customer-apps-") {
        return true;
    }
    hosts.reserved_subdomains.iter().any(|s| *s == l)
}

/// A `Host` header's candidate org-subdomain label in `hosts`' org zone.
/// `None` when the feature is inert (no zone) or the host doesn't shape
/// `<label>.<zone>` with a non-reserved, single-label, dot-free prefix.
pub fn parse_org_subdomain(host: &str, hosts: &HostsConfig) -> Option<String> {
    let zone = hosts.org_subdomain_zone()?;
    parse_org_subdomain_in_zone(host, &zone, hosts)
}

/// The in-zone first label, whatever it is (`app`, `aip`, `pokehouse`, …),
/// reserved or not. Strips a port and a trailing FQDN dot; rejects a bare
/// zone, an empty prefix, or a multi-label prefix (`a.b.<zone>` — the
/// wildcard-hijack shape also guarded for custom-app hosts). The dispatch
/// middleware needs the raw label to tell the product host (serve it) from a
/// reserved-but-unbacked infra host (bounce to app) from an org candidate
/// (resolve).
pub fn parse_host_label_in_zone(host: &str, zone: &str) -> Option<String> {
    let host_no_port = host.split(':').next().unwrap_or(host);
    let host_no_port = host_no_port.trim_end_matches('.'); // tolerate FQDN trailing dot
    let suffix = format!(".{zone}");
    let label = host_no_port.strip_suffix(&suffix)?;
    if label.is_empty() || label.contains('.') {
        return None;
    }
    Some(label.to_ascii_lowercase())
}

/// [`parse_org_subdomain`] in an explicit `zone`: the in-zone label with
/// reserved labels filtered out (they are never org candidates).
pub fn parse_org_subdomain_in_zone(host: &str, zone: &str, hosts: &HostsConfig) -> Option<String> {
    let label = parse_host_label_in_zone(host, zone)?;
    if is_reserved_label(&label, hosts) {
        return None;
    }
    Some(label)
}

/// True when `label` is the canonical product host this fleet must serve
/// (and therefore not redirect). Tracks `OXY_API_URL`
/// ([`HostsConfig::app_host_label`]); falls back to the static `app` /
/// `app-<env>` shape when the app host isn't derivable.
pub fn is_app_host_label(label: &str, hosts: &HostsConfig) -> bool {
    match hosts.app_host_label() {
        Some(app) => label == app,
        None => label == "app" || label.starts_with("app-"),
    }
}
