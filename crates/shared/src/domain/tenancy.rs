//! The tenancy membership port: how a domain asks "is this person in this org,
//! and as what" without naming the membership tables.
//!
//! Tenancy is a generic context, split hexagon-style (domain phase, decided
//! 2026-12-01): this module is its core, vocabulary only, so a domain depends
//! on it and on nothing that reads a database. The driven adapter over
//! `org_members` is `oxy-tenancy`'s (`oxy_tenancy::membership`), and
//! `oxy-server` wires it into `AppState`. A domain is handed the port as a
//! required value and never reads the tables sideways.
//!
//! Shaped from the call sites that exist: the custom-app reach read
//! (`oxy_custom_apps::reach`) asks only for a role. Add a method when a domain
//! call site moves over and needs it, not before.

use uuid::Uuid;

use crate::errors::OxyError;

/// A member's role in an org, lowest to highest: the derived order is the
/// rank, so `Owner > Admin > Member`.
///
/// The kernel's own type, not the Sea-ORM column enum, so a domain asking the
/// port names no entity. The adapter maps one to the other exhaustively.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OrgRole {
    Member,
    Admin,
    Owner,
}

/// What a domain may ask about org membership.
///
/// An `Err` is "could not tell", never "not a member": each call site keeps
/// its own posture for it (the reach read fails closed to "not a member").
#[async_trait::async_trait]
pub trait TenancyMembership: Send + Sync {
    /// `user_id`'s role in `org_id`, or `None` when they hold no membership
    /// there. Org first, then user.
    async fn member_role(&self, org_id: Uuid, user_id: Uuid) -> Result<Option<OrgRole>, OxyError>;
}
