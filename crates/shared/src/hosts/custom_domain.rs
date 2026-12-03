//! The pure half of custom domains: the DNS challenge's spelling, the one
//! spelling a customer's hostname is stored in, and whether a request's `Host`
//! could be one. Each takes the deployment's own zones as an argument
//! ([`super::HostsConfig::platform_zones`]); the lookup, its cache and the
//! zero-argument wrappers are `oxy_host_dispatch::custom_domain_host`'s.

/// The TXT record name a domain's ownership is proved at.
pub const CHALLENGE_LABEL: &str = "_oxygen-challenge";
/// What the TXT record's value starts with; the row's token follows.
pub const CHALLENGE_PREFIX: &str = "oxygen-verification=";

/// `_oxygen-challenge.<domain>`.
pub fn challenge_name(domain: &str) -> String {
    format!("{CHALLENGE_LABEL}.{domain}")
}

/// `oxygen-verification=<token>`.
pub fn challenge_value(token: &str) -> String {
    format!("{CHALLENGE_PREFIX}{token}")
}

// ── Normalization ─────────────────────────────────────────────────────────

/// Why a hostname cannot be a custom domain. The message is the console's.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    #[error("Enter a hostname like app.example.com, without https:// or a path")]
    NotAHostname,
    #[error("An IP address cannot be a custom domain; use a hostname")]
    IpAddress,
    #[error("A custom domain needs at least two labels, like app.example.com")]
    SingleLabel,
    #[error("{0} is reserved and cannot be a custom domain")]
    Reserved(String),
    #[error("{0} is an Oxygen hostname; custom domains must be your own")]
    PlatformZone(String),
}

/// Suffixes that never resolve publicly (RFC 2606 / 6761 / 6762) or name a
/// cluster-internal service. A request whose `Host` ends in one is never looked
/// up, so a probe through the service DNS costs nothing.
const RESERVED_SUFFIXES: &[&str] = &[
    "localhost",
    "local",
    "internal",
    "test",
    "example",
    "invalid",
    "arpa",
];

/// Oxy's own apexes, refused whatever the deployment's environment says: a
/// custom domain under one would let a tenant shadow a platform host.
pub(crate) const PLATFORM_APEXES: &[&str] = &["oxygen-hq.com", "oxy.tech"];

/// The one spelling of a hostname a customer typed: lowercase, punycode for an
/// internationalised name, no trailing dot. Refuses anything that is not a
/// plain public hostname, and anything inside one of `zones`, this
/// deployment's own.
pub fn normalize_domain_against(input: &str, zones: &[String]) -> Result<String, DomainError> {
    let trimmed = input.trim().trim_end_matches('.');
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| matches!(c, '/' | ':' | '@' | '*' | '?' | '#' | ' ' | '\\'))
    {
        return Err(DomainError::NotAHostname);
    }
    let host = match url::Host::parse(trimmed) {
        Ok(url::Host::Domain(d)) => d.to_ascii_lowercase(),
        Ok(url::Host::Ipv4(_) | url::Host::Ipv6(_)) => return Err(DomainError::IpAddress),
        Err(_) => return Err(DomainError::NotAHostname),
    };
    if host.len() > 253 || !host.split('.').all(valid_label) {
        return Err(DomainError::NotAHostname);
    }
    let Some((_, tld)) = host.rsplit_once('.') else {
        return Err(DomainError::SingleLabel);
    };
    // An all-numeric last label is an IPv4 literal `url` did not read as one
    // (`1.2.3`), never a real TLD.
    if tld.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DomainError::IpAddress);
    }
    if let Some(suffix) = RESERVED_SUFFIXES.iter().find(|s| in_zone(&host, s)) {
        return Err(DomainError::Reserved((*suffix).to_string()));
    }
    if let Some(zone) = zones.iter().find(|z| in_zone(&host, z)) {
        return Err(DomainError::PlatformZone(zone.clone()));
    }
    Ok(host)
}

/// A DNS label as a hostname allows it: 1–63 of `[a-z0-9-]`, not starting or
/// ending with a hyphen. Punycode (`xn--…`) passes.
fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `host` is `zone` or a name below it.
fn in_zone(host: &str, zone: &str) -> bool {
    host == zone
        || host
            .strip_suffix(zone)
            .is_some_and(|rest| rest.ends_with('.'))
}

// ── Request-side candidate check ─────────────────────────────────────────

/// The hostname a request's `Host` names, when it could be a custom domain:
/// a dotted, non-IP name outside every zone in `zones` and every reserved
/// suffix. `None` is the fast path every product-host request takes.
pub fn candidate_host_against(host: &str, zones: &[String]) -> Option<String> {
    // An IPv6 literal is bracketed; it is never a custom domain.
    if host.starts_with('[') {
        return None;
    }
    let name = host.split(':').next().unwrap_or(host);
    let name = name.trim_end_matches('.');
    if !name.contains('.') {
        return None;
    }
    let name = name.to_ascii_lowercase();
    if name.parse::<std::net::Ipv4Addr>().is_ok()
        || RESERVED_SUFFIXES.iter().any(|s| in_zone(&name, s))
        || zones.iter().any(|z| in_zone(&name, z))
    {
        return None;
    }
    Some(name)
}

#[cfg(test)]
#[path = "custom_domain_tests.rs"]
mod tests;
