//! The OLTP change stream's pieces that need no web framework and no relay
//! (OLTP change stream design §5.2, §5.3): who made each change, signed
//! ([`provenance`]) and the relay's marks and lease in the platform database
//! ([`relay_marks`]). What a promote did to the capture is `oxy-custom-apps`'
//! (`app_migrations::oltp_install`, beside the `MigrationError` it converts
//! into). The relay itself and its sweep stay in
//! `oxy-api-custom-apps` (`oltp_changes::relay`). What staff read of a stream
//! from the platform database ([`status`]), a resync's vocabulary
//! ([`resync`]) and the relay's names a caller outside it reads
//! ([`relay_vocab`]) came down in custom-apps split C5-prep.

pub mod provenance;
pub mod relay_marks;
pub mod relay_vocab;
pub mod resync;
pub mod status;

use oxy_shared::feature_flags::{FeatureFlags, FlagScope, OLTP_CHANGES};
use uuid::Uuid;

/// Whether `oltp_changes` is on for `org_id`. Off, a production promote
/// installs and removes no capture and opens no store connection for it,
/// whatever its build declares: a publish does what it did before the flag.
pub fn enabled_for(flags: &dyn FeatureFlags, org_id: Uuid) -> bool {
    flags.enabled(OLTP_CHANGES, FlagScope::Org(org_id))
}

/// Whether a build's manifest declares a table to capture: an
/// `oltpChanges.tables` object with at least one entry. Read from the raw
/// manifest JSON the build stores, which the publish already checked; any
/// other shape declares nothing.
pub fn declares_tables(manifest: Option<&serde_json::Value>) -> bool {
    manifest
        .and_then(|m| m.get("oltpChanges"))
        .and_then(|changes| changes.get("tables"))
        .and_then(serde_json::Value::as_object)
        .is_some_and(|tables| !tables.is_empty())
}

/// Whether a build's writes are signed for the change stream: the host signs
/// each production `ctx.oltp` transaction, and a promote each migration file,
/// of a build that declares a table.
///
/// Deliberately not gated on `oltp_changes`. The flag decides what a promote
/// installs, but turning it off removes nothing: capture already installed
/// keeps writing log rows, and a row written unsigned ships as `unverified`
/// with its actor lost. So signing follows what may be installed, and a build
/// that declares tables in an org that never had the flag pays two round
/// trips per transaction for settings nothing reads. Only an app that put
/// `oltpChanges` in its own manifest pays that.
pub fn signs(manifest: Option<&serde_json::Value>) -> bool {
    declares_tables(manifest)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::declares_tables;

    #[test]
    fn only_a_non_empty_tables_object_declares_a_table() {
        let declared = json!({ "oltpChanges": { "tables": { "orders": {} } } });
        assert!(declares_tables(Some(&declared)));
        for manifest in [
            json!({}),
            json!({ "oltpChanges": {} }),
            json!({ "oltpChanges": { "tables": {} } }),
            json!({ "oltpChanges": { "tables": ["orders"] } }),
            json!({ "oltpChanges": true }),
        ] {
            assert!(!declares_tables(Some(&manifest)), "{manifest}");
        }
        assert!(!declares_tables(None));
    }
}
