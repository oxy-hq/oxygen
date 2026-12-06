//! The tag a browser sees for a relation a cached function result depends on
//! (`x-oxy-fn-deps`, `x-oxy-fn-invalidated` and the `__oxy/fn-events`
//! stream; `internal-docs/custom-app-function-read-plane.md`).
//!
//! **Why a MAC and not the name.** A schema and table name says something about
//! an app's data model, and the tags go to every viewer of the app. An
//! `HMAC-SHA256` under a deployment key keyed to the app and environment names
//! the relation to the server alone, and the same relation has a different tag
//! in another app or environment, so a tag learned in one cannot be matched in
//! another. Sixteen hex characters (64 bits) is far past a collision across
//! the relations one app reads.
//!
//! In this crate, not the kernel with [`RelationKey`]: the kernel may not take
//! `hmac` (`scripts/ci/crate-layers.toml`, `[kernel]`), and this crate already
//! signs with it (`oltp_changes::provenance`).
//!
//! **The message.** A versioned domain, then every field length-prefixed (its
//! length as 8 bytes big-endian, then its bytes), as `oltp_changes::provenance`
//! encodes one: the app's 16 bytes, the environment, the plane's code, the
//! home, then schema and table, each a presence byte (`0` absent, `1` present)
//! before its length-prefixed text. No field's bytes can be read as another's,
//! and a wildcard is never the empty name.

use hmac::{Hmac, KeyInit, Mac};
use oxy_shared::read_plane::RelationKey;
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

/// What every tagged message starts with: a new encoding gets a new version.
const MESSAGE_DOMAIN: &[u8] = b"oxy-fn-read-plane-dep:v1\0";

/// Hex characters in a tag.
pub const DEP_TAG_LEN: usize = 16;

/// The domain an org's tag key is derived under: a key of its own, so a tag
/// can never stand in for a provenance MAC, nor one for a tag.
const KEY_DOMAIN: &[u8] = b"oxy-fn-read-plane-dep-key";

/// The key [`dep_tag`] tags `org_id`'s relations with:
/// `HMAC-SHA256(master, domain ‖ org id)`, as the provenance MACs derive
/// theirs (`events::provenance::org_key_for`).
///
/// `master` is the deployment's master key (`oxy_platform::secrets::
/// get_encryption_key`): the KMS-sealed `server_keys` row or
/// `OXY_ENCRYPTION_KEY`, the same on every process of the fleet, so the replica
/// that answered a call (`x-oxy-fn-deps`) and the one holding the browser's
/// `__oxy/fn-events` stream name a relation alike. A key file of a process's
/// own is refused outside `OXY_ROLE=all`, the single process.
pub fn tag_key(master: &[u8; 32], org_id: Uuid) -> [u8; 32] {
    crate::events::provenance::org_key_for(master, KEY_DOMAIN, org_id)
}

/// The tag of relation `r` for `app` in environment `env`, under `key`: the
/// first [`DEP_TAG_LEN`] hex characters of the MAC.
pub fn dep_tag(key: &[u8], app: Uuid, env: &str, r: &RelationKey) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(MESSAGE_DOMAIN);
    field(&mut mac, app.as_bytes());
    field(&mut mac, env.as_bytes());
    field(&mut mac, r.plane.code().as_bytes());
    field(&mut mac, r.home.as_bytes());
    optional(&mut mac, r.schema.as_deref());
    optional(&mut mac, r.table.as_deref());
    let mut tag = hex::encode(mac.finalize().into_bytes());
    tag.truncate(DEP_TAG_LEN);
    tag
}

fn field(mac: &mut HmacSha256, bytes: &[u8]) {
    mac.update(&(bytes.len() as u64).to_be_bytes());
    mac.update(bytes);
}

fn optional(mac: &mut HmacSha256, text: Option<&str>) {
    match text {
        None => mac.update(&[0]),
        Some(text) => {
            mac.update(&[1]);
            field(mac, text.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_shared::read_plane::Plane;

    fn orders() -> RelationKey {
        RelationKey::new(Plane::Oltp, "production", Some("app_x"), Some("orders"))
    }

    #[test]
    fn a_tag_is_sixteen_lowercase_hex_characters_and_stable() {
        let app = Uuid::nil();
        let tag = dep_tag(b"key", app, "production", &orders());
        assert_eq!(tag.len(), DEP_TAG_LEN);
        assert!(
            tag.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(tag, dep_tag(b"key", app, "production", &orders()));
    }

    #[test]
    fn every_input_changes_the_tag() {
        let app = Uuid::nil();
        let base = dep_tag(b"key", app, "production", &orders());
        let wildcard_table = RelationKey {
            table: None,
            ..orders()
        };
        let empty_table = RelationKey {
            table: Some(String::new()),
            ..orders()
        };
        for other in [
            dep_tag(b"other", app, "production", &orders()),
            dep_tag(b"key", Uuid::from_u128(1), "production", &orders()),
            dep_tag(b"key", app, "staging", &orders()),
            dep_tag(
                b"key",
                app,
                "production",
                &RelationKey {
                    plane: Plane::Lake,
                    ..orders()
                },
            ),
            dep_tag(
                b"key",
                app,
                "production",
                &RelationKey {
                    home: "staging".into(),
                    ..orders()
                },
            ),
            dep_tag(
                b"key",
                app,
                "production",
                &RelationKey {
                    schema: Some("app_y".into()),
                    ..orders()
                },
            ),
            dep_tag(b"key", app, "production", &wildcard_table),
            dep_tag(b"key", app, "production", &empty_table),
        ] {
            assert_ne!(other, base);
        }
        assert_ne!(
            dep_tag(b"key", app, "production", &wildcard_table),
            dep_tag(b"key", app, "production", &empty_table),
            "a wildcard is never the empty name"
        );
    }

    /// One deployment key, one org key: the same on every process, another
    /// in another org, and never the master key itself.
    #[test]
    fn the_tag_key_is_per_org_and_stable() {
        let master = [7u8; 32];
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(tag_key(&master, a), tag_key(&master, a));
        assert_ne!(tag_key(&master, a), tag_key(&master, b));
        assert_ne!(tag_key(&master, a), master);
        assert_ne!(tag_key(&[8u8; 32], a), tag_key(&master, a));
    }

    /// Length-prefixed, so moving a byte from one field to the next is a
    /// different message.
    #[test]
    fn fields_cannot_run_into_each_other() {
        let app = Uuid::nil();
        let a = RelationKey::new(Plane::Warehouse, "db", Some("ab"), Some("c"));
        let b = RelationKey::new(Plane::Warehouse, "db", Some("a"), Some("bc"));
        assert_ne!(
            dep_tag(b"k", app, "production", &a),
            dep_tag(b"k", app, "production", &b)
        );
    }
}
