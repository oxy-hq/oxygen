//! The names an app goes by: its URL slug and its display name, each checked
//! where a caller supplies one (the admin console's create and rename, and
//! `/publish`), so neither reaches a schema name, a path or a scaffolded file
//! unchecked.

/// Slugs no app may take: each names a route of the org's own beside the
/// app slug routes under `/customer-apps/{org}/…`, and would shadow the
/// app's. `events` is the org's app events endpoints (`app_events::api`):
/// an app slugged `events` would lose `/customer-apps/{org}/events/health`,
/// `/logs` and the rest to them.
pub const RESERVED_APP_SLUGS: &[&str] = &["events"];

/// Validate that a caller-supplied slug fits the URL-safe shape we
/// auto-derive in [`slugify`](oxy_shared::utils::slugify): lowercase ASCII letters/digits/dashes,
/// 1–63 chars, no leading/trailing dash, no consecutive dashes — and is not
/// one of the [`RESERVED_APP_SLUGS`].
pub fn is_valid_slug(s: &str) -> bool {
    !RESERVED_APP_SLUGS.contains(&s)
        && !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Validate a human-facing display name before it gets substituted
/// into JSON (`oxy-app.json`, `package.json`) and JSX (`App.tsx`)
/// templates. Rejects characters that would break the host language —
/// quotes, backslashes, angle brackets (HTML/JSX), curly braces (JSX
/// expressions), and ASCII control chars including newlines.
///
/// The substituter is intentionally a dumb string-replace so it can
/// be reused by both Rust and TypeScript code paths; pushing
/// validation to the boundary keeps the substituter simple and stops
/// the whole class of injection (JSON-shape, JSX-shape, HTML
/// fragment) at one place. Names that need richer characters can be
/// updated post-scaffold by editing the generated files directly.
pub fn validate_display_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("name must not be empty".into());
    }
    // Count unicode scalar values, not bytes — the error message says
    // "characters" and a CJK app name of 43 characters is otherwise
    // rejected at 129 bytes (3 bytes per char in UTF-8).
    if trimmed.chars().count() > 128 {
        return Err("name must be at most 128 characters".into());
    }
    for c in trimmed.chars() {
        if c.is_control() {
            return Err("name must not contain control characters or newlines".into());
        }
        if matches!(c, '"' | '\\' | '<' | '>' | '{' | '}') {
            return Err(format!(
                "name must not contain the character {c:?} (would break the scaffolded JSON/JSX)"
            ));
        }
    }
    Ok(())
}
