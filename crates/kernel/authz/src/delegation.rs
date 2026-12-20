//! The delegation bound: which platform grants a principal may write.
//!
//! Out of `lib.rs` to keep that file inside its size record; the rule is unchanged.

use chrono::{DateTime, Utc};

use super::{Cap, PlatformRole, PrincipalFacts, Scope};

/// Why a delegation was refused. Carried out to the API so the console can say which
/// bound was hit — "you cannot issue a grant wider than your own" is actionable,
/// "forbidden" sends the operator to ask someone why.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DelegationDenial {
    /// No platform standing at all — not staff.
    NotStaff,
    /// Staff, but this standing does not include [`Cap::ManagePlatformGrants`].
    NoCapability,
    /// The target's role is at or above the actor's own. **This is the arm that refuses
    /// self-edits**, and it does so structurally rather than by comparing identities:
    /// your own row necessarily carries your own role, which is never strictly below it.
    RoleNotBelow,
    /// The target reaches an org the actor's own grant does not.
    ScopeNotContained,
    /// The actor's own grant ends, and the target would outlast it (or never end).
    ExpiryNotContained,
}

impl DelegationDenial {
    /// A stable id for the wire, and the string the console maps to its copy.
    pub fn as_str(self) -> &'static str {
        match self {
            DelegationDenial::NotStaff => "not_staff",
            DelegationDenial::NoCapability => "no_capability",
            DelegationDenial::RoleNotBelow => "role_not_below",
            DelegationDenial::ScopeNotContained => "scope_not_contained",
            DelegationDenial::ExpiryNotContained => "expiry_not_contained",
        }
    }
}

/// **May this principal write a grant of `(target_role × target_scope)`?**
///
/// The delegation bound, and the reason [`Cap::ManagePlatformGrants`] is safe to hand to
/// a Global Admin at all. One rule, stated once:
///
/// > A writable grant must be **strictly weaker** than the writer's own — lower role,
/// > and a scope the writer's own scope wholly contains.
///
/// Three properties fall out of that single sentence rather than needing their own
/// checks, which is why it is written as one:
///
/// * **No self-edit.** Your row carries your role, and a role is not strictly below
///   itself. You cannot re-scope or re-role yourself, so the ceiling holds.
/// * **No peer minting.** A Global Admin cannot create or delete another Global Admin.
///   Who is staff *at the top tier* stays the Global Owner's decision, and a Global
///   Admin cannot manufacture a colleague — or a sockpuppet — to act through.
/// * **No lateral widening.** An operator bounded to Acme can issue App Operators over
///   Acme and nothing else, so a bounded grant cannot launder itself into an unbounded
///   one via a second account.
///
/// Applies identically to create, re-role, re-scope and revoke. **Revoke reads the row
/// being deleted, not the caller's intent** — otherwise a Global Admin deletes a peer's
/// grant, which is both a privilege play and a denial of service on an equal.
///
/// The Global Owner short-circuits: root holds no row, so there is no rank to compare,
/// and a rank lookup for them would find nothing and refuse.
pub fn may_delegate(
    actor: &PrincipalFacts,
    target_role: PlatformRole,
    target_scope: &Scope,
) -> Result<(), DelegationDenial> {
    if actor.is_global_owner {
        return Ok(());
    }
    let standing = actor.platform.as_ref().ok_or(DelegationDenial::NotStaff)?;
    if !standing.holds(Cap::ManagePlatformGrants) {
        return Err(DelegationDenial::NoCapability);
    }
    if target_role.rank() >= standing.role.rank() {
        return Err(DelegationDenial::RoleNotBelow);
    }
    if !standing.scope.contains(target_scope) {
        return Err(DelegationDenial::ScopeNotContained);
    }
    Ok(())
}

/// **May a grant that ends at `actor_ends` write one that ends at `target_ends`?**
///
/// The third bound, beside role and scope: time. `None` is a grant that never ends.
///
/// > A grant that ends can only write grants that end no later than it does.
///
/// Without it an end date is not a control. A contractor made Global Admin until Friday
/// issues an App Operator grant with no end to a second address, and on Saturday still
/// holds standing: the grant laundered itself through time, the way the scope bound
/// stops it laundering itself through reach.
///
/// It is its own function, not a parameter of [`may_delegate`], because the two are asked
/// about different values: `may_delegate` about the role and scope a request names, and
/// this about the end date the row will hold **after** the write, which for an edit that
/// keeps the stored date is only known once the row is read and locked. A grant with no
/// end, held by a writer whose own grant ends, is refused for the same reason: the row
/// would outlast its writer, whoever first made it.
///
/// A revoke asks nothing here: it creates no standing. The Global Owner short-circuits
/// as in `may_delegate`: root holds no row, so it has no end.
pub fn may_delegate_until(
    actor: &PrincipalFacts,
    actor_ends: Option<DateTime<Utc>>,
    target_ends: Option<DateTime<Utc>>,
) -> Result<(), DelegationDenial> {
    if actor.is_global_owner {
        return Ok(());
    }
    match (actor_ends, target_ends) {
        (None, _) => Ok(()),
        (Some(mine), Some(theirs)) if theirs <= mine => Ok(()),
        (Some(_), _) => Err(DelegationDenial::ExpiryNotContained),
    }
}
