//! What a screen is, for every insight keyed by one: heatmaps, form use, the
//! recordings' screen filter and survey answers.
//!
//! A screen is the page's path under the app's base, with its query and hash
//! dropped, except the query parameters the build names in
//! `insights.screenParams` (`oxy_custom_apps::insights`). An app that routes by
//! `?module=tasks` lists `module`, so `/?module=tasks` and `/?module=reports`
//! are two screens; every other parameter (an id, a search) is still dropped,
//! so a screen never splits per record.
//!
//! The recorder and the survey widget (`recorder.js`, `widget.js`) build the
//! same string in the browser, and this rule is applied again to what they
//! send, so a page URL (rrweb's `Meta` event carries the full one) and the
//! recorder's own paths agree. The kept parameters are written in the order the
//! build lists them and encoded as a form (`URLSearchParams` in the browser,
//! `form_urlencoded` here: the same WHATWG serializer), so applying the rule to
//! its own output changes nothing.

use std::borrow::Cow;

use url::form_urlencoded;

/// Longest screen kept, parameters included. A parameter that would pass it is
/// left out rather than cut, so a screen is never half an escape.
pub const MAX_SCREEN_LEN: usize = 256;
/// Characters kept of one parameter's value, before encoding.
const MAX_PARAM_VALUE: usize = 60;

/// The rule for one app's build: its base path and its screen parameters.
#[derive(Debug, Clone, Copy)]
pub struct Screens<'a> {
    base: &'a str,
    params: &'a [String],
}

impl<'a> Screens<'a> {
    pub const fn new(base: &'a str, params: &'a [String]) -> Self {
        Self { base, params }
    }

    /// A URL or path as a screen.
    pub fn of(&self, href: &str) -> String {
        let without_origin = match href.find("://") {
            Some(i) => href[i + 3..]
                .find('/')
                .map_or("/", |slash| &href[i + 3 + slash..]),
            None => href,
        };
        let without_hash = without_origin.split('#').next().unwrap_or("");
        let (path, query) = without_hash.split_once('?').unwrap_or((without_hash, ""));
        let path = self.under_base(path);
        if self.params.is_empty() || query.is_empty() {
            return path;
        }
        self.with_params(path, query)
    }

    /// `path` with the base stripped, starting with `/`, bounded.
    fn under_base(&self, path: &str) -> String {
        let trimmed = self.base.trim_end_matches('/');
        let screen = if !trimmed.is_empty() && path.starts_with(trimmed) {
            &path[trimmed.len()..]
        } else {
            path
        };
        let screen = if screen.starts_with('/') {
            Cow::Borrowed(screen)
        } else {
            Cow::Owned(format!("/{screen}"))
        };
        screen.chars().take(MAX_SCREEN_LEN).collect()
    }

    /// `path` followed by the named parameters `query` holds, in the build's
    /// order: the first value of each, empty ones skipped.
    fn with_params(&self, path: String, query: &str) -> String {
        let pairs: Vec<(Cow<str>, Cow<str>)> = form_urlencoded::parse(query.as_bytes()).collect();
        let mut kept: Vec<(&str, String)> = Vec::new();
        let mut screen = path.clone();
        for key in self.params {
            let Some((_, value)) = pairs.iter().find(|(k, _)| k == key) else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            kept.push((key, value.chars().take(MAX_PARAM_VALUE).collect()));
            let encoded = form_urlencoded::Serializer::new(String::new())
                .extend_pairs(kept.iter().map(|(k, v)| (*k, v.as_str())))
                .finish();
            let candidate = format!("{path}?{encoded}");
            if candidate.chars().count() > MAX_SCREEN_LEN {
                kept.pop();
                continue;
            }
            screen = candidate;
        }
        screen
    }
}

/// The screen parameters a recording's own screens carry: the query keys of
/// the paths the recorder wrote, first seen first. For a reader with no build
/// manifest at hand (the session notes), so a page load's full URL reads as the
/// screen the recorder named.
pub fn keys_in<'p>(paths: impl IntoIterator<Item = &'p str>) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for path in paths {
        let Some((_, query)) = path.split('#').next().unwrap_or("").split_once('?') else {
            continue;
        };
        for (key, _) in form_urlencoded::parse(query.as_bytes()) {
            if !keys.iter().any(|k| *k == key) {
                keys.push(key.into_owned());
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "/customer-apps/acme/ops/";

    fn params(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn without_screen_params_a_screen_is_the_path_alone() {
        let s = Screens::new(BASE, &[]);
        assert_eq!(s.of("https://x.y/customer-apps/acme/ops/a/b?q=1#h"), "/a/b");
        assert_eq!(s.of("/customer-apps/acme/ops/"), "/");
        assert_eq!(s.of("https://x.y"), "/");
        assert_eq!(s.of("/elsewhere"), "/elsewhere");
    }

    #[test]
    fn a_named_parameter_is_part_of_the_screen_and_the_rest_are_dropped() {
        let keys = params(&["module"]);
        let s = Screens::new(BASE, &keys);
        assert_eq!(
            s.of("https://x.y/customer-apps/acme/ops/?id=9&module=tasks#top"),
            "/?module=tasks"
        );
        assert_eq!(s.of("https://x.y/customer-apps/acme/ops/?id=9"), "/");
        assert_eq!(s.of("/customer-apps/acme/ops/?module="), "/");
        assert_eq!(s.of("/?module=a&module=b"), "/?module=a", "the first value");
    }

    #[test]
    fn parameters_follow_the_builds_order_and_its_own_output_is_unchanged() {
        let keys = params(&["module", "view"]);
        let s = Screens::new(BASE, &keys);
        let once = s.of("/customer-apps/acme/ops/list?view=week+plan&x=1&module=r%C3%A9ports%2F1");
        assert_eq!(once, "/list?module=r%C3%A9ports%2F1&view=week+plan");
        assert_eq!(s.of(&once), once, "the recorder's path is stored as sent");
    }

    #[test]
    fn the_keys_a_recordings_screens_carry_are_found_in_order() {
        let keys = keys_in(["/", "/?module=tasks", "/list?module=a&view=b#x"]);
        assert_eq!(keys, ["module", "view"]);
        let s = Screens::new(BASE, &keys);
        assert_eq!(
            s.of("https://h/customer-apps/acme/ops/?id=2&module=tasks"),
            "/?module=tasks"
        );
    }

    #[test]
    fn a_screen_stays_bounded_and_whole() {
        let keys = params(&["a", "b"]);
        let s = Screens::new("/", &keys);
        let long_path = format!("/{}", "p".repeat(230));
        let screen = s.of(&format!("{long_path}?a=short&b={}", "v".repeat(100)));
        assert_eq!(
            screen,
            format!("{long_path}?a=short"),
            "b would pass the bound"
        );
        let value = s.of(&format!("/?a={}", "w".repeat(100)));
        assert_eq!(value, format!("/?a={}", "w".repeat(MAX_PARAM_VALUE)));
        assert!(s.of(&"/".repeat(400)).chars().count() <= MAX_SCREEN_LEN);
    }
}
