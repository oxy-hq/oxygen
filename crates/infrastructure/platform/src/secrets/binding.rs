//! Sealing a tenant's secret to the tenant and the name it is stored under.
//!
//! Every tenant secret is sealed under the one platform master key. Before
//! this, the only thing that kept one tenant's secret from another was the
//! row lookup: a query that returned the wrong row, or a value copied into
//! another row, decrypted like the right one. A **bound** value is sealed with
//! its tenant and name as AES-GCM associated data
//! ([`super::envelope::seal_bound_with_key`]), so it opens only when the reader
//! names the same tenant and name again.
//!
//! Two stores, two framings, one rule:
//!
//! | Store | Unbound (v1) | Bound (v2) |
//! | --- | --- | --- |
//! | `secrets.encrypted_value` (TEXT) | `base64(nonce ‖ ct)` | `v2:` then `base64(nonce ‖ ct)` |
//! | `org_secrets.ciphertext` (BYTEA) | `key_version = 1` | `key_version = 2` |
//!
//! The `v2:` prefix cannot begin an unbound value: `:` is not in the base64
//! alphabet. The associated data is a per-store domain string, the tenant id's
//! 16 bytes, then the name, so a value cannot move between stores, tenants or
//! names. A workspace secret is opened with the project the reader was built
//! for ([`super::secret_manager::SecretManagerService::new`]), not the one on
//! the row, so a row from another project does not open.
//!
//! ## Rollout: read first, write in the next release
//!
//! Both framings are always read. Writing bound values is [`WRITE_BOUND`]. It
//! was off in the release that first read them (oxy-hq/oxygen-internal#5378),
//! because during a rolling deploy the old pods still serve, and a reverted
//! image must still read what the new one wrote. It is on from the release
//! after. Do not revert the image past that first reading release once bound
//! values have been written: an older binary cannot open them. A value already
//! stored stays unbound until it is next written, or until `oxy
//! reseal-secrets` ([`super::reseal`], step three) binds it. That job is off
//! by default and run only when asked, because it narrows the revert floor
//! exactly as [`WRITE_BOUND`] did: once it has run, every value it reached is
//! bound, so an image older than that first reading release cannot open them.
//! Refusing unbound values (step four) comes after a pass has left none.

use base64::{Engine as _, engine::general_purpose};
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use super::envelope;

/// Whether new values are sealed bound. On since the release after the one
/// that first read the bound framing; see the module docs.
pub(crate) const WRITE_BOUND: bool = true;

/// What begins a bound `secrets.encrypted_value`.
pub(super) const WORKSPACE_BOUND_PREFIX: &str = "v2:";
const WORKSPACE_DOMAIN: &[u8] = b"oxy/secrets/v2\0";
const ORG_DOMAIN: &[u8] = b"oxy/org_secrets/v2\0";

/// `org_secrets.key_version` of a value sealed bound to nothing.
pub(crate) const ORG_UNBOUND_VERSION: i16 = 1;
/// `org_secrets.key_version` of a value bound to its org and name.
pub(crate) const ORG_BOUND_VERSION: i16 = 2;

fn associated_data(domain: &[u8], tenant: Uuid, name: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(domain.len() + 16 + name.len());
    aad.extend_from_slice(domain);
    aad.extend_from_slice(tenant.as_bytes());
    aad.extend_from_slice(name.as_bytes());
    aad
}

/// Seal `value` for the `secrets` row `name` of `project_id`, in the framing
/// [`WRITE_BOUND`] picks.
pub(crate) fn seal_workspace_secret(
    key: &[u8; 32],
    project_id: Uuid,
    name: &str,
    value: &str,
) -> Result<String, OxyError> {
    seal_workspace_secret_as(WRITE_BOUND, key, project_id, name, value)
}

pub(super) fn seal_workspace_secret_as(
    bound: bool,
    key: &[u8; 32],
    project_id: Uuid,
    name: &str,
    value: &str,
) -> Result<String, OxyError> {
    if !bound {
        let blob = envelope::seal_with_key(key, value.as_bytes())?;
        return Ok(general_purpose::STANDARD.encode(blob));
    }
    let aad = associated_data(WORKSPACE_DOMAIN, project_id, name);
    let blob = envelope::seal_bound_with_key(key, value.as_bytes(), &aad)?;
    Ok(format!(
        "{WORKSPACE_BOUND_PREFIX}{}",
        general_purpose::STANDARD.encode(blob)
    ))
}

/// Open the `secrets` value `stored` of the row `name`, read for `project_id`:
/// an unbound value as before, a bound one only if it was sealed for this
/// project and name.
pub(crate) fn open_workspace_secret(
    key: &[u8; 32],
    project_id: Uuid,
    name: &str,
    stored: &str,
) -> Result<String, OxyError> {
    let (encoded, aad) = match stored.strip_prefix(WORKSPACE_BOUND_PREFIX) {
        Some(rest) => (rest, associated_data(WORKSPACE_DOMAIN, project_id, name)),
        None => (stored, Vec::new()),
    };
    let blob = general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| OxyError::SecretManager(format!("Invalid encrypted value format: {e}")))?;
    let plaintext = envelope::open_bound_with_key(key, &blob, &aad)?;
    String::from_utf8(plaintext)
        .map_err(|e| OxyError::SecretManager(format!("Invalid UTF-8 in decrypted value: {e}")))
}

/// Seal `plaintext` as `org_id`'s secret `name`, in the framing
/// [`WRITE_BOUND`] picks. Returns the blob and its `key_version`.
pub(crate) fn seal_org_secret(
    key: &[u8; 32],
    org_id: Uuid,
    name: &str,
    plaintext: &[u8],
) -> Result<(Vec<u8>, i16), OxyError> {
    seal_org_secret_as(WRITE_BOUND, key, org_id, name, plaintext)
}

pub(super) fn seal_org_secret_as(
    bound: bool,
    key: &[u8; 32],
    org_id: Uuid,
    name: &str,
    plaintext: &[u8],
) -> Result<(Vec<u8>, i16), OxyError> {
    if !bound {
        return Ok((
            envelope::seal_with_key(key, plaintext)?,
            ORG_UNBOUND_VERSION,
        ));
    }
    let aad = associated_data(ORG_DOMAIN, org_id, name);
    Ok((
        envelope::seal_bound_with_key(key, plaintext, &aad)?,
        ORG_BOUND_VERSION,
    ))
}

/// Open an `org_secrets` blob of `key_version` `version`, stored as `org_id`'s
/// secret `name`.
pub(crate) fn open_org_secret(
    key: &[u8; 32],
    version: i16,
    org_id: Uuid,
    name: &str,
    blob: &[u8],
) -> Result<Vec<u8>, OxyError> {
    match version {
        ORG_UNBOUND_VERSION => envelope::open_with_key(key, blob),
        ORG_BOUND_VERSION => {
            envelope::open_bound_with_key(key, blob, &associated_data(ORG_DOMAIN, org_id, name))
        }
        other => Err(OxyError::SecretManager(format!(
            "unsupported key_version {other} (expected {ORG_UNBOUND_VERSION} or \
             {ORG_BOUND_VERSION})"
        ))),
    }
}

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;
