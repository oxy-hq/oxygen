//! The build's session insights reaching the page (`render_html` →
//! `window.__OXY_APP__.insights` and the loader script).

use super::insights::records_replay;
use super::sources::render_html;
use super::sources::tests::{manifest_with_entries, test_runtime};

/// A build that turns replay on hands its settings to the page; one that
/// also opted out of usage analytics records nothing, and a build that
/// never asked ships no `insights` key at all.
#[test]
fn render_html_hands_the_page_its_builds_insights() {
    let runtime = test_runtime();
    let render = |analytics: bool, replay: bool| {
        let mut manifest = manifest_with_entries();
        manifest.client.analytics = analytics;
        manifest.client.insights = oxy_custom_apps::insights::InsightsPrefs {
            replay,
            mask: vec![".total".into()],
            ..Default::default()
        };
        let rendered = render_html(
            b"<html><head></head></html>",
            std::path::Path::new("index.html"),
            &runtime,
            runtime.app_id,
            Some(manifest),
        );
        String::from_utf8(rendered.body.to_vec()).unwrap()
    };
    let on = render(true, true);
    assert!(
        on.contains(r#""insights":{"replay":true,"mask":[".total"]}"#),
        "{on}"
    );
    assert!(!render(false, true).contains(r#""insights":{"#));
    assert!(!render(true, false).contains(r#""insights":{"#));
    // The loader rides only on a page whose build turned insights on.
    assert!(on.contains("__oxy/replay.js"), "the loader is on the page");
    assert!(!render(false, true).contains("__oxy/replay.js"));
    assert!(!render(true, false).contains("__oxy/replay.js"));
}

/// A chunk is kept only while the build serving now records: replay on and
/// usage analytics not opted out. A build with no manifest never asked.
#[test]
fn a_chunk_is_kept_only_while_the_serving_build_records() {
    let with = |analytics: bool, replay: bool| {
        let mut manifest = manifest_with_entries();
        manifest.client.analytics = analytics;
        manifest.client.insights.replay = replay;
        manifest
    };
    assert!(records_replay(Some(&with(true, true))));
    assert!(!records_replay(Some(&with(true, false))));
    assert!(!records_replay(Some(&with(false, true))));
    assert!(!records_replay(None));
}
