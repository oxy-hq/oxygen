//! Custom-app hosts, `[<env>--]<org>--<slug>.customer-apps[-<cluster>].<zone>`:
//! parsing one, and building one from the deployment's zone. The parsers are
//! structural and need no configuration; the URL builders take the
//! [`HostsConfig`] the zone derives from. The middleware that rewrites these
//! hosts, and the zero-argument wrappers, are
//! `oxy_host_dispatch::custom_apps_host_dispatch`'s.

use super::HostsConfig;
use crate::custom_app_environment::AppEnvironment;

/// A custom-app host, split into the environment it addresses and the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAppHost {
    pub environment: AppEnvironment,
    pub org_slug: String,
    pub app_slug: String,
}

/// Parse `[<env>--]<org>--<slug>.customer-apps[-<cluster>]?.<rest>` from a `Host`
/// header value.
///
/// Rules:
/// - Strips any `:port` tail (so dev-server hosts work).
/// - The second label must be exactly `customer-apps` or start with
///   `customer-apps-` (`customer-apps-dev`, `customer-apps-staging`, …). That
///   suffix names the oxy *cluster*, not the app environment.
/// - The first label splits on `--` into exactly two segments (production) or
///   three (environment first). App slugs cannot contain `--`
///   (`oxy_custom_apps::app_names::is_valid_slug`) and org slugs cannot either
///   (`organizations/ops.rs::is_reserved_slug`), so the split is unambiguous.
/// - A three-segment host must name a non-production environment: production is
///   only ever the bare form, so every environment has exactly one host.
/// - Org and slug are non-empty. Neither can contain `.`, because the first label
///   ends at the first `.` (defence against a crafted host riding the wildcard).
pub fn parse_app_host(host: &str) -> Option<ParsedAppHost> {
    let host_no_port = host.split(':').next().unwrap_or(host);
    let (prefix, rest) = host_no_port.split_once('.')?;
    let second_label = rest.split('.').next()?;
    if second_label != "customer-apps" && !second_label.starts_with("customer-apps-") {
        return None;
    }
    parse_app_label(prefix)
}

/// Parse the first label of a custom-app host, `[<env>--]<org>--<slug>`: the
/// one splitter, shared with the mail address's local part
/// (`hosts::mail_address`), which spells the same three segments.
pub(crate) fn parse_app_label(prefix: &str) -> Option<ParsedAppHost> {
    // Pull at most four segments off the iterator instead of collecting into a Vec:
    // this runs on every custom-app request. The fourth `next()` only tells three
    // segments apart from four or more.
    let mut segments = prefix.split("--");
    let (environment, org, slug) = match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some(org), Some(slug), None, _) => (AppEnvironment::Production, org, slug),
        (Some(env), Some(org), Some(slug), None) => {
            let environment = AppEnvironment::parse(env)?;
            if environment == AppEnvironment::Production {
                return None;
            }
            (environment, org, slug)
        }
        _ => return None,
    };
    if org.is_empty() || slug.is_empty() {
        return None;
    }
    Some(ParsedAppHost {
        environment,
        org_slug: org.to_string(),
        app_slug: slug.to_string(),
    })
}

/// `(org_slug, app_slug)` for a custom-app host **of any environment**; `None`
/// for every other host. The rewrite, the login bounce and the serve plane's
/// "on a subdomain?" all need the app, and the environment is read separately
/// (`oxy_host_dispatch::custom_app_env_request::request_environment`) where it matters.
pub fn parse_subdomain(host: &str) -> Option<(String, String)> {
    let parsed = parse_app_host(host)?;
    Some((parsed.org_slug, parsed.app_slug))
}

/// A DNS label is at most 63 bytes. An environment whose `<env>--<org>--<slug>`
/// label would be longer has no host (spec §3.2).
pub const MAX_HOST_LABEL_LEN: usize = 63;

/// The first host label of `environment` of app `org_slug/app_slug`, or `None`
/// when it would not fit in a DNS label.
pub fn environment_host_label(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Option<String> {
    let label = match environment {
        AppEnvironment::Production => format!("{org_slug}--{app_slug}"),
        other => format!("{other}--{org_slug}--{app_slug}"),
    };
    (label.len() <= MAX_HOST_LABEL_LEN).then_some(label)
}

/// The absolute URL of an app environment's host, e.g.
/// `https://staging--acme--store.customer-apps.oxygen-hq.com/`. `None` when
/// `hosts` derives no custom-apps zone ([`HostsConfig::custom_apps_zone`]) or
/// the label would exceed [`MAX_HOST_LABEL_LEN`]; that environment is then
/// reachable only by the path URL with an explicit credential.
pub fn environment_url_for(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
    hosts: &HostsConfig,
) -> Option<String> {
    let label = environment_host_label(environment, org_slug, app_slug)?;
    let zone = hosts.custom_apps_zone()?;
    Some(format!("https://{label}.{zone}/"))
}

/// The absolute production URL of an app, e.g.
/// `https://mars--command-center.customer-apps-dev.oxygen-hq.com/`. `None` when
/// `hosts` derives no custom-apps zone (a `localhost` deployment); the admin UI
/// then hides the "Subdomain URL" row and the path URL still works.
pub fn subdomain_url_for(org_slug: &str, app_slug: &str, hosts: &HostsConfig) -> Option<String> {
    let zone = hosts.custom_apps_zone()?;
    Some(format!("https://{org_slug}--{app_slug}.{zone}/"))
}
