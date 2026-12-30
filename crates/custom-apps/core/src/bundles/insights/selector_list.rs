//! `insights.mask` and `insights.block`: the selector lists a recording hides,
//! read at publish, and a warning for each entry the publish drops.
//!
//! A dropped selector hides nothing, so what it was meant to hide is recorded
//! as shown. That used to be a server log line only; the app's author, the one
//! person who can fix it, now hears it in the publish answer
//! ([`selector_warnings`]), which `oxyc publish` prints.

/// Selectors kept per list. Each one is matched against every recorded node, so
/// the list is bounded; an app that needs more marks elements with the
/// `oxy-mask` / `oxy-block` classes instead, which cost nothing extra.
pub(super) const MAX_SELECTORS: usize = 32;
/// A selector longer than this, in characters, is not a selector anyone wrote
/// by hand.
const MAX_SELECTOR_LEN: usize = 200;
/// How many of the selectors past the cap their one warning names.
const PAST_THE_CAP_NAMED: usize = 3;
/// How many entries dropped for their shape get a warning (and a log line) of
/// their own, per key; the rest share one that counts them.
const NAMED_DROPS: usize = 10;

/// One publish warning per `mask` / `block` selector the publish drops, naming
/// the selector, its key and why: what it was meant to hide is then recorded
/// as shown, and the app's author is the one person who can fix it. The
/// selectors past the cap share one warning per key ([`warnings_of`]). Empty
/// for a manifest whose selectors are all kept (or that has none). The publish
/// answers them beside its other warnings, so `oxyc publish` prints them; a
/// warning never fails a publish.
pub fn selector_warnings(manifest: &serde_json::Value) -> Vec<String> {
    let Some(block) = manifest.get("insights") else {
        return Vec::new();
    };
    ["mask", "block"]
        .into_iter()
        .flat_map(|key| warnings_of(key, read_selectors(key, block.get(key)).1))
        .collect()
}

/// One warning per entry dropped for what it is, up to [`NAMED_DROPS`], then
/// one counting the rest, then one for all of those past the cap: a list of
/// three hundred would otherwise answer 268 lines that say the same thing and
/// bury the publish's other warnings, and a list of a hundred thousand bad
/// entries would answer an answer many times the size of the manifest.
fn warnings_of(key: &'static str, dropped: Vec<Dropped>) -> Vec<String> {
    let (past, each): (Vec<Dropped>, Vec<Dropped>) =
        dropped.into_iter().partition(|d| d.why == Why::PastTheCap);
    let mut out: Vec<String> = each
        .iter()
        .take(NAMED_DROPS)
        .map(Dropped::warning)
        .collect();
    if each.len() > NAMED_DROPS {
        out.push(more_dropped(key, each.len() - NAMED_DROPS));
    }
    match past.as_slice() {
        [] => {}
        [one] => out.push(one.warning()),
        _ => out.push(past_the_cap(key, &past)),
    }
    out
}

/// The one warning for several selectors past the cap, naming the first few.
fn past_the_cap(key: &'static str, past: &[Dropped]) -> String {
    let named: Vec<String> = past
        .iter()
        .take(PAST_THE_CAP_NAMED)
        .map(|d| format!("{:?}", d.selector))
        .collect();
    let more = match past.len() - named.len() {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!(
        "`insights.{key}` selectors {}{more} were dropped: {}. {}; mark more elements with the \
         `oxy-{key}` class or `data-oxy-{key}` instead.",
        named.join(", "),
        Why::PastTheCap.reason(),
        they_hide_nothing(key),
    )
}

/// The one warning for the entries dropped for their shape past the
/// [`NAMED_DROPS`] that have one each.
fn more_dropped(key: &'static str, n: usize) -> String {
    let shapes = format!(
        "not a string, longer than {MAX_SELECTOR_LEN} characters, or holding `<`, a brace, `;` \
         or a line break"
    );
    if n == 1 {
        let (effect, shown) = it_hides_nothing(key);
        return format!(
            "`insights.{key}` has 1 more entry that was dropped for its shape ({shapes}). It \
             {effect}, so {shown} is recorded as shown."
        );
    }
    format!(
        "`insights.{key}` has {n} more entries that were dropped for their shape ({shapes}). {}.",
        they_hide_nothing(key),
    )
}

/// What one dropped entry of `key` leaves undone, and what is then recorded.
fn it_hides_nothing(key: &str) -> (&'static str, &'static str) {
    match key {
        "mask" => ("masks nothing", "the text it matches"),
        _ => ("blocks nothing", "the element it matches"),
    }
}

/// The same, said of several entries, as a sentence without its full stop.
fn they_hide_nothing(key: &str) -> &'static str {
    match key {
        "mask" => "They mask nothing, so the text they match is recorded as shown",
        _ => "They block nothing, so the elements they match are recorded as shown",
    }
}

/// A `mask` or `block` entry the publish did not keep.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dropped {
    /// `mask` or `block`.
    key: &'static str,
    /// The entry as written (a non-string as its JSON), bounded.
    selector: String,
    why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// The key holds something other than a list.
    NotAList,
    NotAString,
    TooLong,
    UnsafeCharacter,
    /// Past the first [`MAX_SELECTORS`] kept.
    PastTheCap,
}

impl Why {
    fn reason(self) -> String {
        match self {
            Why::NotAList => "it must be a list of selectors".to_string(),
            Why::NotAString => "it is not a string".to_string(),
            Why::TooLong => format!("it is longer than {MAX_SELECTOR_LEN} characters"),
            Why::UnsafeCharacter => "it holds `<`, a brace, `;` or a line break".to_string(),
            Why::PastTheCap => format!("only the first {MAX_SELECTORS} selectors are kept"),
        }
    }
}

impl Dropped {
    /// The warning the publish answers. The selector is quoted with its line
    /// breaks escaped, so one warning stays one line.
    fn warning(&self) -> String {
        let key = self.key;
        let (effect, shown) = it_hides_nothing(key);
        match self.why {
            Why::NotAList => format!(
                "`insights.{key}` is not used: {} (like [\".total\"]), not {}. Nothing in it is \
                 {key}ed: what it names is recorded as shown.",
                self.why.reason(),
                self.selector,
            ),
            Why::NotAString => format!(
                "`insights.{key}` entry {} was dropped: {}. It {effect}.",
                self.selector,
                self.why.reason(),
            ),
            Why::PastTheCap => format!(
                "`insights.{key}` selector {:?} was dropped: {}. It {effect}, so {shown} is \
                 recorded as shown; mark more elements with the `oxy-{key}` class or \
                 `data-oxy-{key}` instead.",
                self.selector,
                self.why.reason(),
            ),
            _ => format!(
                "`insights.{key}` selector {:?} was dropped: {}. It {effect}, so {shown} is \
                 recorded as shown.",
                self.selector,
                self.why.reason(),
            ),
        }
    }
}

/// [`read_selectors`]'s kept list, each drop logged: what the page is handed.
pub(super) fn kept(key: &'static str, value: Option<&serde_json::Value>) -> Vec<String> {
    let (kept, dropped) = read_selectors(key, value);
    let (mut past_the_cap, mut named, mut unnamed) = (0, 0, 0);
    for d in dropped {
        if d.why == Why::PastTheCap {
            past_the_cap += 1;
            continue;
        }
        if named == NAMED_DROPS {
            unnamed += 1;
            continue;
        }
        named += 1;
        tracing::warn!(key, selector = %d.selector, "insights selector dropped: {}", d.why.reason());
    }
    if unnamed > 0 {
        tracing::warn!(
            key,
            "{unnamed} more insights selector(s) dropped for their shape"
        );
    }
    if past_the_cap > 0 {
        tracing::warn!(
            key,
            "{past_the_cap} insights selector(s) dropped: only the first {MAX_SELECTORS} are kept"
        );
    }
    kept
}

/// A selector list, bounded and cleaned, and what was dropped from it. A
/// selector the browser cannot parse is dropped there (the recorder tests each
/// one before using it); here only the shape is checked: a string, of sane
/// length, with no characters that have no business in a selector and could
/// close the inline script it is served in (`<`, braces, `;`, a line break). A
/// child combinator (`>`) is an ordinary selector and is kept: the page is
/// handed the list escaped (`rewrite.rs`), so `>` cannot close anything. An
/// empty entry, and a key left out or `null`, is nothing to keep and nothing
/// to warn about.
fn read_selectors(
    key: &'static str,
    value: Option<&serde_json::Value>,
) -> (Vec<String>, Vec<Dropped>) {
    let dropped = |selector: String, why| Dropped { key, selector, why };
    let items = match value {
        None | Some(serde_json::Value::Null) => return (Vec::new(), Vec::new()),
        Some(serde_json::Value::Array(items)) => items,
        Some(other) => {
            return (
                Vec::new(),
                vec![dropped(clip(&other.to_string()), Why::NotAList)],
            );
        }
    };
    let mut kept: Vec<String> = Vec::new();
    let mut out: Vec<Dropped> = Vec::new();
    for item in items {
        let selector = item.as_str().map(str::trim).unwrap_or_default();
        match selector_shape(item, selector) {
            Err(why) => out.push(dropped(as_written(item), why)),
            Ok(()) if selector.is_empty() => {}
            Ok(()) if kept.len() >= MAX_SELECTORS => {
                out.push(dropped(clip(selector), Why::PastTheCap));
            }
            Ok(()) => kept.push(selector.to_string()),
        }
    }
    (kept, out)
}

/// Why `selector` (`item` trimmed) is not kept, if it is not.
fn selector_shape(item: &serde_json::Value, selector: &str) -> Result<(), Why> {
    if !item.is_string() {
        Err(Why::NotAString)
    } else if selector.chars().count() > MAX_SELECTOR_LEN {
        Err(Why::TooLong)
    } else if selector.contains(['<', '\n', '\r', '{', '}', ';']) {
        Err(Why::UnsafeCharacter)
    } else {
        Ok(())
    }
}

/// An entry as a warning names it: a string trimmed, anything else as its
/// JSON; bounded either way.
fn as_written(item: &serde_json::Value) -> String {
    match item.as_str() {
        Some(s) => clip(s.trim()),
        None => clip(&item.to_string()),
    }
}

/// A selector as a warning or a log line shows it: bounded.
fn clip(selector: &str) -> String {
    selector.chars().take(80).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A dropped selector used to be a server log line only: the author never
    /// heard, and the text it meant to hide was recorded. Each drop is now one
    /// publish warning naming the key, the selector and why.
    #[test]
    fn each_dropped_selector_is_one_warning_naming_key_selector_and_why() {
        let warnings = selector_warnings(&json!({ "insights": {
            "replay": true,
            "mask": [".total", ".rt-bad{color:red}", 7, "  ", "#cash > .amount"],
            "block": [".rt-sig;", "<x", ".photo", ".a\n.b", "x".repeat(201)]
        } }));
        assert_eq!(warnings.len(), 6, "{warnings:#?}");
        assert_eq!(
            warnings[0],
            "`insights.mask` selector \".rt-bad{color:red}\" was dropped: it holds `<`, a brace, \
             `;` or a line break. It masks nothing, so the text it matches is recorded as shown."
        );
        assert_eq!(
            warnings[1],
            "`insights.mask` entry 7 was dropped: it is not a string. It masks nothing."
        );
        assert!(
            warnings[2].starts_with("`insights.block` selector \".rt-sig;\" was dropped"),
            "{}",
            warnings[2]
        );
        assert!(
            warnings[2]
                .ends_with("It blocks nothing, so the element it matches is recorded as shown."),
            "{}",
            warnings[2]
        );
        assert!(warnings[3].contains("selector \"<x\""), "{}", warnings[3]);
        // A line break is escaped, so one warning stays one line.
        assert!(
            warnings[4].contains(r#"selector ".a\n.b""#),
            "{}",
            warnings[4]
        );
        assert!(!warnings.iter().any(|w| w.contains('\n')));
        assert!(
            warnings[5].contains("it is longer than 200 characters"),
            "{}",
            warnings[5]
        );
        assert!(warnings[5].len() < 400, "a long selector is clipped");
    }

    /// The warnings and the page agree: what is warned about is exactly what
    /// the page is not handed.
    #[test]
    fn a_kept_selector_is_never_warned_about() {
        let manifest = json!({ "insights": {
            "replay": true,
            "mask": [".total", "#cash > .amount", "table>tr>td.name", "[data-staff-name]"],
            "block": ["  .photo  ", ""]
        } });
        assert!(selector_warnings(&manifest).is_empty());
        assert!(selector_warnings(&json!({})).is_empty());
        assert!(selector_warnings(&json!({ "insights": { "replay": true } })).is_empty());
        assert!(selector_warnings(&json!({ "insights": { "mask": null } })).is_empty());
    }

    #[test]
    fn each_selector_past_the_cap_is_warned_with_the_class_to_use_instead() {
        let list = |n: usize| -> Vec<serde_json::Value> {
            (0..n).map(|i| json!(format!(".c{i}"))).collect()
        };
        let manifest = json!({ "insights": { "replay": true, "mask": list(33) } });
        assert_eq!(
            kept("mask", manifest["insights"].get("mask")).len(),
            MAX_SELECTORS
        );
        let warnings = selector_warnings(&manifest);
        assert_eq!(warnings.len(), 1, "{warnings:#?}");
        assert!(
            warnings[0].starts_with(
                "`insights.mask` selector \".c32\" was dropped: only the first 32 selectors are kept."
            ),
            "{}",
            warnings[0]
        );
        assert!(warnings[0].contains("`oxy-mask` class"), "{}", warnings[0]);
        let manifest = json!({ "insights": { "replay": true, "mask": list(35) } });
        assert_eq!(
            selector_warnings(&manifest),
            [
                "`insights.mask` selectors \".c32\", \".c33\", \".c34\" were dropped: only the \
              first 32 selectors are kept. They mask nothing, so the text they match is recorded \
              as shown; mark more elements with the `oxy-mask` class or `data-oxy-mask` instead."
            ]
        );
    }

    /// Three hundred selectors used to answer 268 near-identical warnings,
    /// burying the publish's others, and log as many lines.
    #[test]
    fn selectors_past_the_cap_share_one_warning_that_counts_them() {
        let many: Vec<serde_json::Value> = (0..300).map(|i| json!(format!(".c{i}"))).collect();
        let manifest = json!({ "insights": { "replay": true, "mask": [";bad"], "block": many } });
        let warnings = selector_warnings(&manifest);
        assert_eq!(warnings.len(), 2, "{warnings:#?}");
        assert!(warnings[0].contains("selector \";bad\""), "{}", warnings[0]);
        assert!(
            warnings[1].starts_with(
                "`insights.block` selectors \".c32\", \".c33\", \".c34\" and 265 more were dropped"
            ),
            "{}",
            warnings[1]
        );
        assert!(warnings[1].contains("`oxy-block` class"), "{}", warnings[1]);
        assert!(
            warnings[1].contains("the elements they match are recorded as shown"),
            "{}",
            warnings[1]
        );
    }

    /// Every entry dropped for its shape used to be its own warning and log
    /// line, so a list of a hundred thousand bad entries answered as many
    /// warnings (about 38 times the size of the manifest). The first few are
    /// named; the rest share one warning that counts them.
    #[test]
    fn entries_dropped_for_their_shape_are_named_up_to_a_bound_then_counted() {
        let bad: Vec<serde_json::Value> = (0..1000).map(|i| json!(format!(".c{i};"))).collect();
        let manifest = json!({ "insights": { "replay": true, "mask": bad, "block": [7, ".ok"] } });
        let warnings = selector_warnings(&manifest);
        assert_eq!(warnings.len(), NAMED_DROPS + 2, "{warnings:#?}");
        assert!(warnings[0].contains("selector \".c0;\""), "{}", warnings[0]);
        assert_eq!(
            warnings[NAMED_DROPS],
            "`insights.mask` has 990 more entries that were dropped for their shape (not a \
             string, longer than 200 characters, or holding `<`, a brace, `;` or a line break). \
             They mask nothing, so the text they match is recorded as shown."
        );
        assert_eq!(
            warnings[NAMED_DROPS + 1],
            "`insights.block` entry 7 was dropped: it is not a string. It blocks nothing."
        );
        let exactly: Vec<serde_json::Value> = (0..NAMED_DROPS + 1)
            .map(|i| json!(format!(".c{i};")))
            .collect();
        let warnings = selector_warnings(&json!({ "insights": { "mask": exactly } }));
        assert_eq!(warnings.len(), NAMED_DROPS + 1, "{warnings:#?}");
        assert!(warnings[NAMED_DROPS].starts_with("`insights.mask` has 1 more entry that was"));
        let at_the_bound: Vec<serde_json::Value> =
            (0..NAMED_DROPS).map(|i| json!(format!(".c{i};"))).collect();
        let warnings = selector_warnings(&json!({ "insights": { "mask": at_the_bound } }));
        assert_eq!(
            warnings.len(),
            NAMED_DROPS,
            "no \"0 more\" warning: {warnings:#?}"
        );
        assert!(
            warnings.iter().all(|w| w.contains("was dropped")),
            "{warnings:#?}"
        );
    }

    /// The cap is 200 characters, as the warning and the docs say, not 200
    /// bytes: a selector naming a value in Japanese is not "too long" at 83.
    #[test]
    fn the_length_cap_counts_characters_not_bytes() {
        let japanese = format!("[data-name=\"{}\"]", "日本語".repeat(23));
        assert!(japanese.len() > MAX_SELECTOR_LEN);
        let manifest = json!({ "insights": { "replay": true, "mask": [japanese.clone()] } });
        assert!(selector_warnings(&manifest).is_empty());
        assert_eq!(kept("mask", manifest["insights"].get("mask")), [japanese]);
        let too_long = json!({ "insights": { "mask": ["é".repeat(201)] } });
        assert!(selector_warnings(&too_long)[0].contains("longer than 200 characters"));
        let at_the_cap = json!({ "insights": { "mask": ["é".repeat(MAX_SELECTOR_LEN)] } });
        assert!(
            selector_warnings(&at_the_cap).is_empty(),
            "200 characters is allowed"
        );
    }

    /// A list written as one string used to mask nothing without a word.
    #[test]
    fn a_key_that_is_not_a_list_is_one_warning() {
        let manifest = json!({ "insights": { "replay": true, "mask": ".sales-total" } });
        assert!(kept("mask", manifest["insights"].get("mask")).is_empty());
        assert_eq!(
            selector_warnings(&manifest),
            [
                "`insights.mask` is not used: it must be a list of selectors (like [\".total\"]), \
              not \".sales-total\". Nothing in it is masked: what it names is recorded as shown."
            ]
        );
    }
}
