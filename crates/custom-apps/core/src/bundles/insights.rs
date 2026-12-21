//! `insights` in `oxy-app.json`: what an app turns on of the platform's
//! session insights (session replay, and the heatmaps and live view built on
//! it).
//!
//! ```json
//! "insights": {
//!   "replay": true,
//!   "mask": [".sales-total", "[data-staff-name]"],
//!   "block": [".id-photo"],
//!   "screenParams": ["module"]
//! }
//! ```
//!
//! **Off unless the build turns it on.** Usage analytics (`analytics`) defaults
//! on because it records names and counts; a recording copies the screen, so an
//! app has to ask for it. `analytics: false` wins over `insights.replay: true`:
//! a build that opted out of the platform watching its pages has opted out of
//! the platform recording them.
//!
//! **What is masked.** Every input's value, always (passwords are never even
//! captured). Page text is recorded as shown unless its element matches a
//! `mask` selector (text replaced with `*`) or a `block` selector (the element is
//! not recorded; playback shows an empty box of its size). The author marks what
//! is sensitive; the masking runs in the browser, so masked text never leaves
//! the device.
//!
//! **What a screen is.** Heatmaps, form use, the recordings' screen filter and
//! survey triggers all key on a screen: the page's path, its query dropped. An
//! app that routes by a query parameter (`?module=tasks`) names it in
//! `screenParams`, and that parameter becomes part of the screen
//! (`/?module=tasks`); every other parameter is still dropped, so an id never
//! splits a screen per record. The rule itself lives with the serve path
//! (`oxy_api_custom_apps_serve::replay::screens`) and its two browser copies.
//!
//! Read at publish like the rest of [`crate::asset_manifest::ClientPrefs`], and
//! never able to fail a publish: an unreadable block is "off".

use serde::{Deserialize, Serialize};

/// Selectors kept per list. Each one is matched against every recorded node, so
/// the list is bounded; an app that needs more marks elements with the
/// `oxy-mask` / `oxy-block` classes instead, which cost nothing extra.
const MAX_SELECTORS: usize = 32;
/// A selector longer than this is not a selector anyone wrote by hand.
const MAX_SELECTOR_LEN: usize = 200;
/// Query parameters that can name a screen. A screen is a place in the app,
/// so a handful is plenty; more is a list of record ids.
const MAX_SCREEN_PARAMS: usize = 5;
const MAX_SCREEN_PARAM_LEN: usize = 40;

/// The build's insights settings, as carried in the asset manifest and handed
/// to the page in `window.__OXY_APP__.insights`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InsightsPrefs {
    /// Record sessions for replay.
    #[serde(default)]
    pub replay: bool,
    /// CSS selectors whose text is masked in a recording.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask: Vec<String>,
    /// CSS selectors whose elements are left out of a recording.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block: Vec<String>,
    /// In-app surveys (`crate::survey_defs`). Shown whatever `analytics`
    /// says: a survey is the app asking, not the platform watching.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surveys: Vec<crate::survey_defs::SurveyDef>,
    /// Query parameters that are part of a screen (`module` for an app that
    /// routes by `?module=`). Used by the recorder, the survey widget's
    /// triggers and the server's screen rule alike.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screen_params: Vec<String>,
}

impl InsightsPrefs {
    /// Read `insights` out of a raw `oxy-app.json`. Anything unreadable is the
    /// default (off), never an error.
    pub fn from_manifest_json(manifest: &serde_json::Value) -> Self {
        let Some(block) = manifest.get("insights") else {
            return Self::default();
        };
        Self {
            replay: block
                .get("replay")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            mask: selectors(block.get("mask")),
            block: selectors(block.get("block")),
            surveys: crate::survey_defs::surveys_of(block.get("surveys")),
            screen_params: screen_params(block.get("screenParams")),
        }
    }

    /// Nothing turned on: left out of `window.__OXY_APP__` entirely, so an app
    /// that never asked for insights ships not one byte more.
    pub fn is_empty(&self) -> bool {
        !self.replay && self.mask.is_empty() && self.block.is_empty() && self.surveys.is_empty()
    }

    /// What the page is handed: everything when the build records, only its
    /// surveys (and the screen rule their triggers use) when it does not (no
    /// replay, or `analytics: false`).
    pub fn for_page(&self, analytics: bool) -> Self {
        if self.records(analytics) {
            self.clone()
        } else {
            Self {
                surveys: self.surveys.clone(),
                screen_params: self.screen_params.clone(),
                ..Self::default()
            }
        }
    }

    /// Whether the runtime should record this build's pages. `analytics` is the
    /// build's usage opt-out, which also turns recording off.
    pub fn records(&self, analytics: bool) -> bool {
        analytics && self.replay
    }
}

/// A selector list, bounded and cleaned. A selector the browser cannot parse is
/// dropped there (the recorder tests each one before using it); here only the
/// shape is checked: a string, of sane length, with no characters that have no
/// business in a selector and could close the inline script it is served in
/// (`<`, braces, `;`, a line break). A child combinator (`>`) is an ordinary
/// selector and is kept: the page is handed the list escaped
/// (`rewrite.rs`), so `>` cannot close anything. Each selector dropped is
/// logged, since what it was meant to hide is then recorded in clear.
fn selectors(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(serde_json::Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let selector = item.as_str().map(str::trim).unwrap_or_default();
        match selector_shape(item, selector) {
            Err(why) => {
                tracing::warn!(selector = %clip(selector), "insights selector dropped: {why}");
            }
            Ok(()) if !selector.is_empty() => out.push(selector.to_string()),
            Ok(()) => {}
        }
    }
    if out.len() > MAX_SELECTORS {
        let past = out.len() - MAX_SELECTORS;
        tracing::warn!(
            "{past} insights selector(s) dropped: only the first {MAX_SELECTORS} are kept"
        );
        out.truncate(MAX_SELECTORS);
    }
    out
}

/// Why `selector` (`item` trimmed) is not kept, if it is not. An empty one is
/// nothing to keep and nothing to warn about.
fn selector_shape(item: &serde_json::Value, selector: &str) -> Result<(), &'static str> {
    if !item.is_string() {
        Err("not a string")
    } else if selector.len() > MAX_SELECTOR_LEN {
        Err("too long")
    } else if selector.contains(['<', '\n', '\r', '{', '}', ';']) {
        Err("it holds <, a brace, ; or a line break")
    } else {
        Ok(())
    }
}

/// A selector as a log line shows it: bounded.
fn clip(selector: &str) -> String {
    selector.chars().take(80).collect()
}

/// Query parameter names, bounded: a plain name (letters, digits, `_ . -`),
/// each once, in the order given. Anything else is dropped, never an error.
fn screen_params(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(serde_json::Value::Array(items)) = value else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for name in items.iter().filter_map(serde_json::Value::as_str) {
        let plain = !name.is_empty()
            && name.len() <= MAX_SCREEN_PARAM_LEN
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
        if plain && !out.iter().any(|n| n == name) && out.len() < MAX_SCREEN_PARAMS {
            out.push(name.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replay_is_off_unless_asked_for() {
        assert!(!InsightsPrefs::from_manifest_json(&json!({})).replay);
        assert!(!InsightsPrefs::from_manifest_json(&json!({ "insights": {} })).replay);
        assert!(
            !InsightsPrefs::from_manifest_json(&json!({ "insights": { "replay": "yes" } })).replay
        );
        assert!(
            InsightsPrefs::from_manifest_json(&json!({ "insights": { "replay": true } })).replay
        );
    }

    #[test]
    fn the_analytics_opt_out_also_stops_recording() {
        let prefs = InsightsPrefs::from_manifest_json(&json!({ "insights": { "replay": true } }));
        assert!(prefs.records(true));
        assert!(!prefs.records(false));
    }

    #[test]
    fn selectors_are_bounded_and_cleaned() {
        let mut many: Vec<serde_json::Value> = (0..50).map(|i| json!(format!(".c{i}"))).collect();
        many.push(json!("</script><script>alert(1)</script>"));
        many.push(json!(7));
        let prefs = InsightsPrefs::from_manifest_json(&json!({
            "insights": { "replay": true, "mask": many, "block": ["  .photo  ", "", "a{b}"] }
        }));
        assert_eq!(prefs.mask.len(), MAX_SELECTORS);
        assert!(prefs.mask.iter().all(|s| !s.contains('<')));
        assert_eq!(prefs.block, vec![".photo".to_string()]);
    }

    /// A child combinator is an ordinary selector: dropping it recorded in
    /// clear the text it was written to hide. `<`, braces, `;` and newlines
    /// still go (the list is served inside a script).
    #[test]
    fn a_child_combinator_is_kept_and_unsafe_characters_are_not() {
        let prefs = InsightsPrefs::from_manifest_json(&json!({ "insights": {
            "replay": true,
            "mask": [".total", "#cash > .amount", "table>tr>td.name"],
            "block": ["<x", ".a{b}", ".a;", ".a\n.b", ".photo"]
        } }));
        assert_eq!(
            prefs.mask,
            [".total", "#cash > .amount", "table>tr>td.name"]
        );
        assert_eq!(prefs.block, [".photo"]);
    }

    #[test]
    fn surveys_reach_the_page_even_when_recording_does_not() {
        let prefs = InsightsPrefs::from_manifest_json(&json!({ "insights": {
            "replay": true, "mask": [".x"],
            "surveys": [{ "id": "s", "questions": [{ "id": "q", "type": "nps", "prompt": "Recommend us?" }] }]
        } }));
        let off = prefs.for_page(false);
        assert!(!off.replay && off.mask.is_empty());
        assert_eq!(off.surveys.len(), 1);
        assert_eq!(prefs.for_page(true), prefs);
    }

    #[test]
    fn screen_params_are_plain_names_kept_once_and_bounded() {
        let prefs = InsightsPrefs::from_manifest_json(&json!({ "insights": {
            "screenParams": ["module", "module", "a b", "</script>", 7, "", "view", "x1", "x2", "x3", "x4"]
        } }));
        assert_eq!(prefs.screen_params, ["module", "view", "x1", "x2", "x3"]);
        let wire = serde_json::to_value(&prefs).unwrap();
        assert_eq!(
            wire["screenParams"][0], "module",
            "the page reads screenParams"
        );
    }

    #[test]
    fn survey_triggers_keep_the_screen_rule_when_nothing_is_recorded() {
        let prefs = InsightsPrefs::from_manifest_json(&json!({ "insights": {
            "screenParams": ["module"],
            "surveys": [{ "id": "s", "questions": [{ "id": "q", "type": "nps", "prompt": "Recommend us?" }] }]
        } }));
        assert_eq!(prefs.for_page(false).screen_params, ["module"]);
    }

    #[test]
    fn an_empty_list_is_left_out_of_the_page() {
        let prefs = InsightsPrefs {
            replay: true,
            ..Default::default()
        };
        assert_eq!(serde_json::to_string(&prefs).unwrap(), r#"{"replay":true}"#);
    }
}
