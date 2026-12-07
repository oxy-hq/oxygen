//! What a query-mode answer says about its bytes: the `etag` a browser
//! revalidates with, and the dependency tags it is told to watch.

use std::sync::OnceLock;

use base64::Engine;
use oxy_custom_apps_data::read_plane_tag::{dep_tag, tag_key};
use oxy_shared::read_plane::ReadSet;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use oxy_custom_apps_runtime::read_plane::wire::{ALL_DEPS, ETAG_CHARS, MAX_DEP_TAGS};

/// The `etag` of an answer: base64url of the SHA-256 of its status and
/// body, cut to [`ETAG_CHARS`], in quotes. The same bytes always give the
/// same tag, on every instance.
pub fn etag_of(http_status: u16, body: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(http_status.to_be_bytes());
    digest.update(body);
    let mut tag = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.finalize());
    tag.truncate(ETAG_CHARS);
    format!("\"{tag}\"")
}

/// Whether an `if-none-match` header names `etag`: `*`, or a list holding
/// it, weak or strong.
pub fn matches_if_none_match(header: &str, etag: &str) -> bool {
    header.split(',').map(str::trim).any(|candidate| {
        candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
    })
}

/// The key `org_id`'s dependencies are tagged under: the org's tag key
/// (`read_plane_tag::tag_key`) from the deployment's master key, which is
/// fleet-wide because it seals secrets. The tags of one relation agree
/// across the fleet, and with what the fan-out's event stream names.
pub fn deps_key(org_id: Uuid) -> [u8; 32] {
    static MASTER: OnceLock<[u8; 32]> = OnceLock::new();
    tag_key(MASTER.get_or_init(crate::functions::master_key), org_id)
}

/// The `x-oxy-fn-deps` value of a result `org_id`'s `app` computed in
/// `env` that read `read_set`: its tags, sorted, or [`ALL_DEPS`] past
/// [`MAX_DEP_TAGS`].
pub fn deps_header(org_id: Uuid, app: Uuid, env: &str, read_set: &ReadSet) -> String {
    if read_set.relations.is_empty() {
        return String::new();
    }
    tags_header(&deps_key(org_id), app, env, read_set)
}

fn tags_header(key: &[u8], app: Uuid, env: &str, read_set: &ReadSet) -> String {
    if read_set.relations.len() > MAX_DEP_TAGS {
        return ALL_DEPS.to_string();
    }
    let mut tags: Vec<String> = read_set
        .relations
        .iter()
        .map(|r| dep_tag(key, app, env, r))
        .collect();
    tags.sort();
    tags.dedup();
    tags.join(",")
}

#[cfg(test)]
mod tests {
    use oxy_shared::read_plane::{Plane, RelationKey};

    use super::*;

    #[test]
    fn the_etag_names_status_and_bytes() {
        let tag = etag_of(200, b"[1]");
        assert_eq!(tag.len(), ETAG_CHARS + 2);
        assert!(tag.starts_with('"') && tag.ends_with('"'));
        assert_eq!(tag, etag_of(200, b"[1]"));
        assert_ne!(tag, etag_of(200, b"[2]"));
        assert_ne!(tag, etag_of(203, b"[1]"));
    }

    #[test]
    fn if_none_match_reads_lists_weak_tags_and_star() {
        let tag = etag_of(200, b"[1]");
        assert!(matches_if_none_match(&tag, &tag));
        assert!(matches_if_none_match(&format!("\"x\", W/{tag}"), &tag));
        assert!(matches_if_none_match("*", &tag));
        assert!(!matches_if_none_match("\"x\"", &tag));
        assert!(!matches_if_none_match("", &tag));
    }

    #[test]
    fn past_the_tag_limit_a_result_depends_on_everything() {
        let read = |n: usize| ReadSet {
            relations: (0..n)
                .map(|i| {
                    RelationKey::new(
                        Plane::Oltp,
                        "production",
                        Some("app"),
                        Some(&format!("t{i}")),
                    )
                })
                .collect(),
            ..ReadSet::default()
        };
        let (key, app) = ([7; 32], Uuid::from_u128(1));
        let listed = tags_header(&key, app, "production", &read(MAX_DEP_TAGS));
        assert_eq!(listed.split(',').count(), MAX_DEP_TAGS);
        assert_eq!(
            tags_header(&key, app, "production", &read(MAX_DEP_TAGS + 1)),
            ALL_DEPS
        );
        assert_eq!(tags_header(&key, app, "production", &read(0)), "");
    }
}
