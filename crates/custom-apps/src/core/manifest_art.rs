//! [`icon_art_urls`]: a manifest's `icon` and `art` as the URLs every surface
//! shows (custom-apps split C11 prep, from the launcher's
//! `workspace_custom_apps`). A child of `manifest`, which re-exports it.

use super::{OxyAppManifest, safe_relative_art_path};

/// Resolve a manifest's `icon`/`art` relative paths to same-origin URLs under
/// the app's canonical bundle URL, returning `(icon_url, art_url)`. Shared by
/// the homepage launcher list and the admin apps list so every surface shows
/// the same picture from the one manifest source. See the
/// `oxy-app-visual-identity` skill. Here, below both surfaces, since
/// custom-apps split C11 prep: it is pure, over the manifest and
/// [`safe_relative_art_path`].
///
/// ## `?v=<production's build id>`
///
/// Icon and art are unfingerprinted bundle-root files, so a bare URL is only
/// ever `public, max-age=300` at the origin — a longer lifetime would show a
/// stale picture after a publish. Every launcher render past five minutes paid
/// a round trip and an auth check per image as a result. Naming the published
/// build in the URL gives each publish its own URL, which lets the serve route
/// (`custom_apps_serve::headers::cache_control_for`) answer `immutable` for it.
///
/// `v` is the `app_builds` **primary key** (production's `app_environments.build_id`), not the
/// engineer-facing `app_builds.build_id` string: the pk is what a promote or
/// rollback repoints, and it is what the serve route compares `v` against.
///
/// `None` — never published — emits the bare URL exactly as before; there is no
/// build to pin, so the origin keeps its revalidating policy. The `?` cannot
/// collide with a query already in the path: `safe_relative_art_path` rejects
/// `?` and `#`.
pub fn icon_art_urls(
    manifest: Option<&OxyAppManifest>,
    org_slug: &str,
    app_slug: &str,
    production_build: Option<uuid::Uuid>,
) -> (Option<String>, Option<String>) {
    let Some(m) = manifest else {
        return (None, None);
    };
    // Trailing slash matches `build_pretty_url`, so the relative path appends
    // to a valid same-origin URL.
    let base = oxy_shared::utils::custom_app_url::build_pretty_url(org_slug, app_slug);
    let version = production_build
        .map(|id| format!("?v={id}"))
        .unwrap_or_default();
    let to_url = |p: &str| format!("{base}{p}{version}");
    let icon = m
        .icon
        .as_deref()
        .filter(|p| safe_relative_art_path(p))
        .map(to_url);
    let art = m
        .art
        .as_deref()
        .filter(|p| safe_relative_art_path(p))
        .map(to_url);
    (icon, art)
}

/// [`icon_art_urls`]: the `?v=` build pin and the unsafe-path drop.
#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn manifest_with_images() -> OxyAppManifest {
        serde_json::from_value(serde_json::json!({
            "schemaVersion": 2,
            "slug": "x",
            "icon": "icon.svg",
            "art": "shots/card.png"
        }))
        .unwrap()
    }

    #[test]
    fn no_manifest_means_no_urls() {
        assert_eq!(
            icon_art_urls(None, "acme", "ops", Some(Uuid::from_u128(1))),
            (None, None)
        );
    }

    /// Each publish gets its own image URLs, which is what lets the serve route
    /// call them `immutable` instead of revalidating every five minutes.
    #[test]
    fn icon_and_art_urls_carry_the_published_build() {
        let build = Uuid::from_u128(0x2a);
        let (icon, art) = icon_art_urls(Some(&manifest_with_images()), "acme", "ops", Some(build));
        assert_eq!(
            icon.as_deref(),
            Some(format!("/customer-apps/acme/ops/icon.svg?v={build}").as_str())
        );
        assert_eq!(
            art.as_deref(),
            Some(format!("/customer-apps/acme/ops/shots/card.png?v={build}").as_str())
        );
    }

    /// Never published: no build to pin, so the URL is exactly what it was
    /// before pinning existed — no `?v=`, not even an empty one.
    #[test]
    fn an_unpublished_app_gets_the_bare_urls() {
        let (icon, art) = icon_art_urls(Some(&manifest_with_images()), "acme", "ops", None);
        assert_eq!(icon.as_deref(), Some("/customer-apps/acme/ops/icon.svg"));
        assert_eq!(
            art.as_deref(),
            Some("/customer-apps/acme/ops/shots/card.png")
        );
    }

    #[test]
    fn unsafe_icon_path_is_dropped_but_other_fields_survive() {
        let m: OxyAppManifest = serde_json::from_value(serde_json::json!({
            "schemaVersion": 2,
            "slug": "x",
            "art": "card.png",
            "icon": "../escape.svg"
        }))
        .unwrap();
        let (icon, art) = icon_art_urls(Some(&m), "acme", "ops", Some(Uuid::from_u128(3)));
        assert!(
            icon.is_none(),
            "an escaping path must not become a URL, pinned or not"
        );
        assert_eq!(
            art.as_deref(),
            Some(format!("/customer-apps/acme/ops/card.png?v={}", Uuid::from_u128(3)).as_str())
        );
    }

    #[test]
    fn unsafe_art_paths_are_rejected() {
        let cases: &[(&str, bool)] = &[
            ("../x.png", false),
            ("/abs.png", false),
            ("https://evil/x.png", false),
            ("a\\b.png", false),
            ("card.png?v=1", false),
            ("card.png#anchor", false),
            ("card.png", true),
            ("shots/card.png", true),
        ];
        for (path, expect_some) in cases {
            let result = safe_relative_art_path(path);
            assert_eq!(
                result, *expect_some,
                "safe_relative_art_path({path:?}) should be {expect_some}"
            );
        }
    }
}
