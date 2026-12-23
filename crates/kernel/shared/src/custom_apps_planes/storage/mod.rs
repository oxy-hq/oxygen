//! The storage plane's vocabulary: the silo an environment's `ctx.storage`
//! calls work in ([`silo`]), the error every storage call answers with, and
//! the two checks that keep a caller's key inside its silo ([`normalize_in`],
//! [`validate_in`]). Pure: the object stores that act on these keys, the
//! quota, metering and retention, are `oxy_custom_apps::storage`'s.

pub mod handoff;
pub mod silo;

use uuid::Uuid;

pub use silo::Silo;

/// The env var naming the custom-app asset bucket. A name, not a read: the
/// custom-apps core (`planes/storage`) and `oxy_surface_core::config::BootConfig`
/// (`documents_bucket`) each read it, and `oxy-server`'s boot check names it.
pub const BUCKET_VAR: &str = "OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("s3 error: {0}")]
    S3(String),
    #[error("filesystem storage error: {0}")]
    Io(String),
    /// A key/pathname that escapes the invoking app's silo, or an unsafe name.
    #[error("storage access denied: {0}")]
    Denied(String),
    /// Over a configured size ceiling.
    #[error("storage payload too large: {0}")]
    TooLarge(String),
    /// The target already exists and `allow_overwrite` was not set.
    #[error("storage conflict: {0}")]
    AlreadyExists(String),
    /// A copy names a source that was never written. `get` and `head` answer
    /// that with `Ok(None)`; a copy has nothing to answer with, so it is an
    /// error — one both stores raise in this shape, which the host-call
    /// classifier reads as `not_found` (control flow) rather than a failure.
    #[error("storage object not found: {0}")]
    NotFound(String),
    /// A presign was requested but no object-store bucket is configured.
    #[error("object storage not configured: {0}")]
    NotConfigured(String),
    #[error("invalid storage request: {0}")]
    Invalid(String),
}

/// Sanitize one path segment: keep `[A-Za-z0-9._-]`, collapse anything else to
/// `_`, strip leading dots (no `..` or hidden-file surprises), bound the length.
fn sanitize_segment(segment: &str) -> String {
    let mut out = clean_segment(segment);
    out.truncate(120);
    out
}

/// [`sanitize_segment`] before its length is bounded.
fn clean_segment(segment: &str) -> String {
    let mut out: String = segment
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while out.starts_with('.') {
        out.remove(0);
    }
    out
}

/// Normalize a caller-chosen pathname into a full, validated key inside
/// `silo`. Each segment is sanitized independently so `/` still nests (an app
/// can organize `generated/2026/q1.pdf`) while `..` can never escape. Outside
/// production a production key is re-rooted here, so a write never lands in
/// production's silo.
///
/// `add_random_suffix` inserts a short random component before the extension,
/// which is how a caller keeps a human-readable name without risking collisions.
pub fn normalize_in(
    silo: &Silo,
    pathname: &str,
    add_random_suffix: bool,
) -> Result<String, StorageError> {
    let trimmed = pathname.trim().trim_start_matches('/');
    // Accept an already-prefixed key so a round-tripped key from list()/put() can
    // be handed straight back in.
    let prefix = silo.prefix();
    let relative = silo.relative(trimmed).unwrap_or(trimmed);
    if relative.is_empty() {
        return Err(StorageError::Invalid(
            "pathname must not be empty".to_string(),
        ));
    }
    let mut segments: Vec<String> = relative
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(sanitize_segment)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return Err(StorageError::Invalid(format!(
            "pathname '{pathname}' has no usable segments"
        )));
    }
    if add_random_suffix {
        let last = segments.pop().expect("non-empty checked above");
        let suffix = Uuid::new_v4().simple().to_string()[..8].to_string();
        segments.push(match last.rsplit_once('.') {
            // Keep the extension last so content-type sniffing still works.
            Some((stem, ext)) if !stem.is_empty() => format!("{stem}-{suffix}.{ext}"),
            _ => format!("{last}-{suffix}"),
        });
    }
    Ok(format!("{prefix}{}", segments.join("/")))
}

/// The cross-tenant defense: a key handed back to us MUST sit inside `silo`
/// and carry no traversal. Returns the key in `silo`. Outside
/// production a production key is accepted and re-rooted: a delete of it
/// removes the environment's copy, never production's object.
pub fn validate_in(silo: &Silo, key: &str) -> Result<String, StorageError> {
    let key = key.trim().trim_start_matches('/');
    let relative = silo.relative(key).ok_or_else(|| {
        StorageError::Denied(format!("key '{key}' is outside this app's storage"))
    })?;
    if relative.split('/').any(|seg| seg == ".." || seg == ".") {
        return Err(StorageError::Denied(format!(
            "key '{key}' contains a path traversal"
        )));
    }
    if relative.is_empty() {
        return Err(StorageError::Invalid("key must name an object".to_string()));
    }
    Ok(silo.key(relative))
}
