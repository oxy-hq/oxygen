//! Where tapping a notification lands.
//!
//! An app says *where in the app* (`/lists/42`); the platform says *where the
//! app is*. Three apps each built that second half by hand — a hard-coded URL,
//! an `APP_URL` secret, a template prop nobody passed — and two of the three
//! were broken. So the app's link is stored relative to the app and resolved
//! here, per surface:
//!
//! - the **inbox** is read on whatever host the reader is on, so it gets the
//!   relative path URL, `/customer-apps/<org>/<app>/lists/42`;
//! - **email and Slack** leave the product, so they get an absolute URL: the
//!   environment's own host when the deployment has a custom-apps zone, the
//!   admin host's path URL otherwise. Both hosts come from [`AppHosts`], the
//!   port over the deployment's host config.

use super::ports::AppHosts;
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::utils::custom_app_url::build_pretty_url;

// The app-link check is vocabulary, in the contracts crate; kept at its old path.
pub use oxy_notifications_contracts::links::{MAX_LINK_LEN, validate_app_link};

/// `link` appended to a base that ends in `/`.
fn join(base: &str, link: Option<&str>) -> String {
    match link.map(|l| l.trim_start_matches('/')) {
        Some(rest) if !rest.is_empty() => format!("{base}{rest}"),
        _ => base.to_string(),
    }
}

/// The link the inbox shows: relative, so it resolves on any host.
pub fn inbox_href(org_slug: &str, app_slug: Option<&str>, link: Option<&str>) -> Option<String> {
    match app_slug {
        Some(app) => Some(join(&build_pretty_url(org_slug, app), link)),
        // A platform notice's link is already a product path.
        None => link.map(str::to_string),
    }
}

/// The link an email or a Slack message carries: absolute, or `None` when this
/// deployment does not know its own address. `hosts` says where this
/// deployment is reached.
pub fn absolute_url(
    hosts: &dyn AppHosts,
    org_slug: &str,
    app_slug: Option<&str>,
    environment: &AppEnvironment,
    link: Option<&str>,
) -> Option<String> {
    let Some(app) = app_slug else {
        let base = hosts.admin_base_url()?;
        return Some(format!("{base}{}", link.unwrap_or("/")));
    };
    if let Some(host) = hosts.environment_url(environment, org_slug, app) {
        return Some(join(&host, link));
    }
    // No custom-apps zone: production is still reachable by its path URL on
    // the admin host. Another environment is only reachable by its own host,
    // so it gets no link rather than one that opens production.
    if *environment != AppEnvironment::Production {
        return None;
    }
    let base = hosts.admin_base_url()?;
    Some(join(
        &format!("{base}{}", build_pretty_url(org_slug, app)),
        link,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inbox_gets_the_apps_relative_path_url() {
        assert_eq!(
            inbox_href("acme", Some("store-ops"), Some("/lists/42")).as_deref(),
            Some("/customer-apps/acme/store-ops/lists/42")
        );
        assert_eq!(
            inbox_href("acme", Some("store-ops"), None).as_deref(),
            Some("/customer-apps/acme/store-ops/")
        );
        assert_eq!(
            inbox_href("acme", None, Some("/work/1")).as_deref(),
            Some("/work/1")
        );
    }
}
