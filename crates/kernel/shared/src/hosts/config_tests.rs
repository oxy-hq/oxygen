use std::collections::HashMap;

use super::*;

fn hosts(pairs: &[(&str, &str)]) -> HostsConfig {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    HostsConfig::parse(&|name| map.get(name).cloned())
}

#[test]
fn zones_are_normalised_and_empty_ones_dropped() {
    let h = hosts(&[
        ("OXY_ORG_SUBDOMAIN_ZONE", ".Dev.Oxygen-HQ.com."),
        ("OXY_CUSTOM_APPS_ZONE", "   "),
        ("OXY_RESERVED_SUBDOMAINS", "pokehouse, Special ,,"),
        ("OXY_CUSTOM_DOMAIN_TARGET", " Edge.Oxygen-HQ.com. "),
    ]);
    assert_eq!(h.explicit_org_zone.as_deref(), Some("dev.oxygen-hq.com"));
    assert_eq!(h.explicit_custom_apps_zone, None);
    assert_eq!(h.reserved_subdomains, vec!["pokehouse", "special"]);
    assert_eq!(
        h.custom_domain_target.as_deref(),
        Some("edge.oxygen-hq.com")
    );
}

#[test]
fn the_org_zone_derives_only_from_a_bare_app_host() {
    let prod = hosts(&[("OXY_API_URL", "https://app.oxygen-hq.com/api")]);
    assert_eq!(prod.org_subdomain_zone().as_deref(), Some("oxygen-hq.com"));
    let dev = hosts(&[("OXY_API_URL", "https://app-dev.oxygen-hq.com/api")]);
    assert_eq!(dev.org_subdomain_zone(), None);
    assert_eq!(
        dev.custom_apps_zone().as_deref(),
        Some("customer-apps-dev.oxygen-hq.com")
    );
    let local = hosts(&[("OXY_API_URL", "http://localhost:3000/api")]);
    assert_eq!(local.org_subdomain_zone(), None);
    assert_eq!(local.custom_apps_zone(), None);
    assert_eq!(
        local.admin_base_url().as_deref(),
        Some("http://localhost:3000")
    );
}

#[test]
fn the_custom_apps_zone_falls_back_to_the_org_zone() {
    let h = hosts(&[
        ("OXY_API_URL", "https://aip.dev.oxy.tech/api"),
        ("OXY_ORG_SUBDOMAIN_ZONE", "dev.oxy.tech"),
    ]);
    assert_eq!(
        h.custom_apps_zone().as_deref(),
        Some("customer-apps.dev.oxy.tech")
    );
}

#[test]
fn a_malformed_api_url_fails_validation_and_derives_nothing() {
    let h = hosts(&[("OXY_API_URL", "app.oxygen-hq.com/api")]);
    assert_eq!(h.validate().unwrap_err().var, "OXY_API_URL");
    assert_eq!(h.admin_base_url(), None);
    assert_eq!(h.org_subdomain_zone(), None);
    assert_eq!(hosts(&[]).validate(), Ok(()));
}

#[test]
fn the_mail_domain_is_normalised_and_unset_means_no_address() {
    assert_eq!(
        hosts(&[("OXY_MAIL_IN_DOMAIN", " Mail.Oxygen-HQ.com. ")])
            .mail_in_domain
            .as_deref(),
        Some("mail.oxygen-hq.com")
    );
    assert_eq!(hosts(&[("OXY_MAIL_IN_DOMAIN", "  ")]).mail_in_domain, None);
    assert_eq!(hosts(&[]).mail_in_domain, None);
}

#[test]
fn the_queue_and_bucket_are_trimmed_and_blank_means_unset() {
    let h = hosts(&[
        (
            "OXY_MAIL_IN_QUEUE_URL",
            " https://sqs.us-west-2.amazonaws.com/1/mail-in \n",
        ),
        ("OXY_MAIL_IN_BUCKET", "oxy-dev-mail-in "),
    ]);
    assert_eq!(
        h.mail_in_queue_url.as_deref(),
        Some("https://sqs.us-west-2.amazonaws.com/1/mail-in")
    );
    assert_eq!(h.mail_in_bucket.as_deref(), Some("oxy-dev-mail-in"));
    let blank = hosts(&[("OXY_MAIL_IN_QUEUE_URL", "  "), ("OXY_MAIL_IN_BUCKET", "")]);
    assert_eq!(
        (blank.mail_in_queue_url, blank.mail_in_bucket),
        (None, None)
    );
}
