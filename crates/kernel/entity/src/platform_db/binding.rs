//! Binding a value sealed through [`PlatformDb`] to the row it is stored in.
//!
//! Review gap G16 (`internal-docs/2026-12-13-reference-architecture-review.md`):
//! every tenant's sealed value is under the one platform master key, so before
//! this the only thing keeping one tenant's Airhouse bearer, OLTP password or
//! camera device secret from another's was the row lookup. A value copied into
//! another row, or a query that returned the wrong row, opened like the right
//! one. A **bound** value is sealed with a [`Binding`] as AES-GCM associated
//! data: the column it is stored in and the stable ids of its row. It opens only
//! when the reader names the same column and row again. Workspace and org
//! secrets were bound the same way first (`oxy_platform::secrets::binding`).
//!
//! ## What each column is bound to
//!
//! Only ids that never change on update: a row's own id where it has one the
//! writer knows before the insert, else its parent's id and the role name that
//! keys it. The column's name is the domain, so a value cannot move between
//! columns either.
//!
//! | Column | Bound to |
//! | --- | --- |
//! | `airhouse_tenants.bearer_ciphertext` | `workspace_id` |
//! | `oltp_tenants.owner_password_ciphertext` | `id` |
//! | `oltp_tenants.analyst_password_ciphertext` | `id` |
//! | `oltp_roles.password_ciphertext` | `tenant_row_id`, `role_name` |
//! | `oltp_branches.owner_password_ciphertext` | `id` |
//! | `oltp_branch_roles.password_ciphertext` | `branch_row_id`, `role_name` |
//! | `oltp_env_branches.owner_password_ciphertext` | `id` |
//! | `oltp_env_branch_roles.password_ciphertext` | `env_branch_row_id`, `role_name` |
//! | `device_registry.device_secret` | `device_id` |
//!
//! The associated data is `oxy/bound/v2/`, the column, a NUL, the id's 16
//! bytes, then the role name if there is one. The name is the only
//! variable-length part and comes last, and no column contains a NUL, so two
//! bindings with the same bytes are the same binding.
//!
//! ## Framing: the tag tells them apart
//!
//! The camera column already starts with a version byte, so a bound device
//! secret is `0x02` then the envelope (`oxy_cameras::secrets`). The Airhouse
//! and OLTP columns are a bare `BYTEA` of `nonce ‖ ciphertext ‖ tag` with no
//! version column, and a random nonce has no byte a marker could reserve: any
//! prefix is a valid start of an unbound value, 1 in 2^(8 × its length).
//!
//! So those columns keep the same bytes and [`open`] tells the framings apart
//! by the AES-GCM tag, which authenticates the associated data. An unbound
//! value is sealed with empty associated data, a bound one with its non-empty
//! [`Binding`], and a blob opens under exactly one of the two (the other fails
//! its tag but for a 2^-128 forgery chance). [`open`] tries unbound first,
//! which is every value stored today, then bound. This never weakens a bound
//! value: it opens only as its own row, never as unbound, and nobody without
//! the key can turn one into the other. A version column would have needed a
//! migration and still would not have helped a revert: an older image that
//! rotates a password rewrites the ciphertext and leaves the version column
//! it does not know about saying "bound".
//!
//! ## Rollout: read first, write in the next release
//!
//! Both framings are always read. Writing bound values waited on
//! [`WRITE_BOUND`], off in the release that first read them
//! ([oxy-hq/oxygen-internal#5388]): during a rolling deploy the old pods still
//! serve, and a reverted image must still read what the new one wrote. It is
//! on since the next release (step two), so an image older than #5388 cannot
//! open a value this one writes: a revert stops at #5388's release. A value
//! already stored stays unbound until it is next written (a rotation, a
//! re-mint, a re-cut), or until `oxy reseal-secrets`
//! (`oxy_platform::secrets::reseal`, step three) seals it again bound to its
//! row, compare-and-swap on the old ciphertext so a concurrent rotation wins.
//! That job is off by default and run only when asked: like turning
//! [`WRITE_BOUND`] on, it narrows the revert floor, since an image older than
//! #5388 cannot open what it wrote. Refusing unbound values is a later step
//! still (step four), after a re-seal pass has left none.
//!
//! [oxy-hq/oxygen-internal#5388]: https://github.com/oxy-hq/oxygen-internal/pull/5388

use sea_orm::prelude::Uuid;

use super::PlatformDb;

/// Whether new values are sealed bound. On since the release after the one
/// that first read the bound framing; see the module docs. Mirrors
/// `oxy_platform::secrets::binding::WRITE_BOUND` for workspace and org
/// secrets.
pub const WRITE_BOUND: bool = true;

const DOMAIN: &[u8] = b"oxy/bound/v2/";

/// What a sealed value is bound to: its column and the stable ids of its row.
/// Built only through the per-column constructors, so a writer and a reader
/// of one column cannot assemble it differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    aad: Vec<u8>,
}

impl Binding {
    fn new(column: &str, row: Uuid, name: Option<&str>) -> Self {
        let name = name.unwrap_or_default();
        let mut aad = Vec::with_capacity(DOMAIN.len() + column.len() + 17 + name.len());
        aad.extend_from_slice(DOMAIN);
        aad.extend_from_slice(column.as_bytes());
        aad.push(0);
        aad.extend_from_slice(row.as_bytes());
        aad.extend_from_slice(name.as_bytes());
        Self { aad }
    }

    /// `airhouse_tenants.bearer_ciphertext` of the workspace's tenant row.
    pub fn airhouse_bearer(workspace_id: Uuid) -> Self {
        Self::new("airhouse_tenants.bearer_ciphertext", workspace_id, None)
    }

    /// `oltp_tenants.owner_password_ciphertext` of the tenant row `tenant_row_id`.
    pub fn oltp_tenant_owner(tenant_row_id: Uuid) -> Self {
        Self::new(
            "oltp_tenants.owner_password_ciphertext",
            tenant_row_id,
            None,
        )
    }

    /// `oltp_tenants.analyst_password_ciphertext` of the tenant row `tenant_row_id`.
    pub fn oltp_tenant_analyst(tenant_row_id: Uuid) -> Self {
        Self::new(
            "oltp_tenants.analyst_password_ciphertext",
            tenant_row_id,
            None,
        )
    }

    /// `oltp_roles.password_ciphertext` of `role_name` in the tenant row
    /// `tenant_row_id`.
    pub fn oltp_role(tenant_row_id: Uuid, role_name: &str) -> Self {
        Self::new(
            "oltp_roles.password_ciphertext",
            tenant_row_id,
            Some(role_name),
        )
    }

    /// `oltp_branches.owner_password_ciphertext` of the branch row `branch_row_id`.
    pub fn oltp_branch_owner(branch_row_id: Uuid) -> Self {
        Self::new(
            "oltp_branches.owner_password_ciphertext",
            branch_row_id,
            None,
        )
    }

    /// `oltp_branch_roles.password_ciphertext` of `role_name` on the branch row
    /// `branch_row_id`.
    pub fn oltp_branch_role(branch_row_id: Uuid, role_name: &str) -> Self {
        Self::new(
            "oltp_branch_roles.password_ciphertext",
            branch_row_id,
            Some(role_name),
        )
    }

    /// `oltp_env_branches.owner_password_ciphertext` of the environment branch
    /// row `env_branch_row_id`.
    pub fn oltp_env_branch_owner(env_branch_row_id: Uuid) -> Self {
        Self::new(
            "oltp_env_branches.owner_password_ciphertext",
            env_branch_row_id,
            None,
        )
    }

    /// `oltp_env_branch_roles.password_ciphertext` of `role_name` on the
    /// environment branch row `env_branch_row_id`.
    pub fn oltp_env_branch_role(env_branch_row_id: Uuid, role_name: &str) -> Self {
        Self::new(
            "oltp_env_branch_roles.password_ciphertext",
            env_branch_row_id,
            Some(role_name),
        )
    }

    /// `device_registry.device_secret` of `device_id`.
    pub fn camera_device_secret(device_id: Uuid) -> Self {
        Self::new("device_registry.device_secret", device_id, None)
    }

    /// The AES-GCM associated data this binding seals with.
    pub fn associated_data(&self) -> &[u8] {
        &self.aad
    }
}

/// Seal `plaintext` for the row `at` names, in the framing [`WRITE_BOUND`]
/// picks. The result is a bare envelope either way; [`open`] reads both.
pub fn seal<E>(
    port: &(impl PlatformDb<Error = E> + ?Sized),
    at: &Binding,
    plaintext: &[u8],
) -> Result<Vec<u8>, E> {
    seal_as(WRITE_BOUND, port, at, plaintext)
}

/// [`seal`] with the framing chosen by the caller: for tests, and the release
/// that turns [`WRITE_BOUND`] on.
pub fn seal_as<E>(
    bound: bool,
    port: &(impl PlatformDb<Error = E> + ?Sized),
    at: &Binding,
    plaintext: &[u8],
) -> Result<Vec<u8>, E> {
    if bound {
        port.seal_bound(plaintext, at.associated_data())
    } else {
        port.seal(plaintext)
    }
}

/// Open a bare envelope stored in the row `at` names: an unbound value as
/// before, a bound one only if it was sealed for this column and row. On
/// failure the error is the unbound attempt's, the one every caller saw before.
pub fn open<E>(
    port: &(impl PlatformDb<Error = E> + ?Sized),
    at: &Binding,
    sealed: &[u8],
) -> Result<Vec<u8>, E> {
    port.open(sealed).or_else(|unbound| {
        port.open_bound(sealed, at.associated_data())
            .map_err(|_| unbound)
    })
}

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;
