//! The address mail comes in at: `<org>--<app>@<domain>` for production,
//! `staging--<org>--<app>@<domain>` and `<dev-handle>--<org>--<app>@<domain>`
//! for the other environments (`internal-docs/2026-12-11-document-intake-design.md`
//! §5.3). One app has a shorter one: an org's app named [`INBOX_APP_SLUG`] also
//! gets the mail sent to `<org>@<domain>`, the one address a customer has to
//! remember, and hands each document to the app it belongs to.
//!
//! The local part is the first label of the app's host, so it is split by the
//! same code (`app_host::parse_app_label`), and a deployment's `<domain>`
//! (`OXY_MAIL_IN_DOMAIN`) is an argument here: nothing in this module reads the
//! environment.

use super::app_host::{MAX_HOST_LABEL_LEN, environment_host_label, parse_app_label};
use crate::custom_app_environment::AppEnvironment;

/// The slug of the app that takes the mail sent to an org's own address,
/// `<org>@<domain>`. An org without such an app has no address of its own.
pub const INBOX_APP_SLUG: &str = "inbox";

/// The app environment, org slug and app slug an address names.
pub type MailTarget = (AppEnvironment, String, String);

/// What `addr` names on `domain`: `None` for an address of another domain, or
/// whose local part is not an app's. Compared lower-case, so a sender's
/// capitals reach the same app.
pub fn parse_mail_address(addr: &str, domain: &str) -> Option<MailTarget> {
    let (local, host) = addr.trim().rsplit_once('@')?;
    let domain = domain.trim();
    if domain.is_empty() || !host.eq_ignore_ascii_case(domain) {
        return None;
    }
    let local = local.to_ascii_lowercase();
    // Slugs and dev handles are `[a-z0-9-]`: nothing else is an app's address,
    // and a `.` or a quote must not ride a local part into the splitter.
    let plain = local
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !plain || local.len() > MAX_HOST_LABEL_LEN {
        return None;
    }
    if is_org_label(&local) {
        return Some((
            AppEnvironment::Production,
            local,
            INBOX_APP_SLUG.to_string(),
        ));
    }
    let parsed = parse_app_label(&local)?;
    Some((parsed.environment, parsed.org_slug, parsed.app_slug))
}

/// Whether a local part is an org's slug alone: one segment, so it cannot be
/// read as an app's `<org>--<app>` label too.
fn is_org_label(local: &str) -> bool {
    !local.is_empty() && local.len() <= MAX_HOST_LABEL_LEN && !local.contains("--")
}

/// The address `environment` of `org_slug/app_slug` receives mail at on
/// `domain`: the org's own for production's [`INBOX_APP_SLUG`], whose
/// `<org>--inbox@` spelling keeps working. `None` when the local part would not fit in a DNS label
/// ([`MAX_HOST_LABEL_LEN`]), as an environment's host has none then.
pub fn mail_address(
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
    domain: &str,
) -> Option<String> {
    let is_inbox = *environment == AppEnvironment::Production && app_slug == INBOX_APP_SLUG;
    if is_inbox && is_org_label(org_slug) {
        return Some(format!("{org_slug}@{}", domain.trim()));
    }
    let local = environment_host_label(environment, org_slug, app_slug)?;
    Some(format!("{local}@{}", domain.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn dev(handle: &str) -> AppEnvironment {
        AppEnvironment::Dev {
            handle: handle.into(),
        }
    }

    #[test]
    fn production_staging_and_sandbox_addresses_parse() {
        let d = "in.example.com";
        assert_eq!(
            parse_mail_address("madyolks--receipts@in.example.com", d),
            Some((
                AppEnvironment::Production,
                "madyolks".into(),
                "receipts".into()
            ))
        );
        assert_eq!(
            parse_mail_address("staging--madyolks--receipts@in.example.com", d),
            Some((
                AppEnvironment::Staging,
                "madyolks".into(),
                "receipts".into()
            ))
        );
        assert_eq!(
            parse_mail_address("dev-luong--madyolks--receipts@in.example.com", d),
            Some((dev("luong"), "madyolks".into(), "receipts".into()))
        );
    }

    #[test]
    fn the_local_part_and_domain_compare_lower_case() {
        assert_eq!(
            parse_mail_address("MadYolks--Receipts@IN.Example.COM", "in.example.com"),
            Some((
                AppEnvironment::Production,
                "madyolks".into(),
                "receipts".into()
            ))
        );
    }

    #[test]
    fn an_address_that_is_not_an_apps_is_nothing() {
        let d = "in.example.com";
        for addr in [
            "madyolks--receipts@other.example.com",
            "madyolks--receipts@in.example.com.evil.test",
            "@in.example.com",
            "mady olks@in.example.com",
            "madyolks@other.example.com",
            "production--madyolks--receipts@in.example.com",
            "a--b--c--d@in.example.com",
            "madyolks--receipts",
            "--receipts@in.example.com",
            "madyolks--@in.example.com",
            "mady.olks--receipts@in.example.com",
            "",
        ] {
            assert_eq!(parse_mail_address(addr, d), None, "{addr:?}");
        }
        assert_eq!(parse_mail_address("a--b@in.example.com", ""), None);
    }

    #[test]
    fn an_orgs_own_address_is_its_inbox_apps() {
        let d = "in.example.com";
        let inbox = Some((
            AppEnvironment::Production,
            "poke-house".to_string(),
            "inbox".to_string(),
        ));
        assert_eq!(parse_mail_address("Poke-House@in.example.com", d), inbox);
        assert_eq!(
            parse_mail_address("poke-house--inbox@in.example.com", d),
            inbox
        );
        assert_eq!(
            mail_address(&AppEnvironment::Production, "poke-house", "inbox", d),
            Some("poke-house@in.example.com".to_string())
        );
    }

    /// Only production has the short address: `staging@` is an org's slug, not
    /// an environment of one.
    #[test]
    fn a_test_environment_of_the_inbox_keeps_its_long_address() {
        let d = "in.example.com";
        assert_eq!(
            mail_address(&AppEnvironment::Staging, "acme", "inbox", d),
            Some("staging--acme--inbox@in.example.com".to_string())
        );
        assert_eq!(
            mail_address(&dev("a1"), "acme", "inbox", d),
            Some("dev-a1--acme--inbox@in.example.com".to_string())
        );
        assert_eq!(
            mail_address(&AppEnvironment::Production, "acme", "inbox-two", d),
            Some("acme--inbox-two@in.example.com".to_string())
        );
    }

    #[test]
    fn an_address_builds_from_its_parts_and_a_long_one_has_none() {
        assert_eq!(
            mail_address(
                &AppEnvironment::Production,
                "acme",
                "store",
                "in.example.com"
            ),
            Some("acme--store@in.example.com".to_string())
        );
        assert_eq!(
            mail_address(&dev("a1"), "acme", "store", "in.example.com"),
            Some("dev-a1--acme--store@in.example.com".to_string())
        );
        let long = "x".repeat(40);
        assert_eq!(
            mail_address(&AppEnvironment::Production, &long, &long, "in.example.com"),
            None
        );
    }

    fn slug() -> impl Strategy<Value = String> {
        "[a-z0-9]{1,8}(-[a-z0-9]{1,4}){0,2}"
    }

    fn environment() -> impl Strategy<Value = AppEnvironment> {
        prop_oneof![
            Just(AppEnvironment::Production),
            Just(AppEnvironment::Staging),
            "[a-z0-9]{1,6}".prop_map(|handle| AppEnvironment::Dev { handle }),
        ]
    }

    proptest! {
        #[test]
        fn an_address_round_trips(
            env in environment(),
            org in slug(),
            app in prop_oneof![slug(), Just(INBOX_APP_SLUG.to_string())],
            domain in "[a-z]{1,8}\\.example\\.com",
        ) {
            let address = mail_address(&env, &org, &app, &domain).expect("short slugs fit");
            prop_assert_eq!(
                parse_mail_address(&address, &domain),
                Some((env.clone(), org.clone(), app.clone()))
            );
            prop_assert_eq!(
                parse_mail_address(&address.to_uppercase(), &domain),
                Some((env, org, app))
            );
        }
    }
}
