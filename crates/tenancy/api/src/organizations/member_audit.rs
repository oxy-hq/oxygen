//! The audit entry for a person joining an org by accepting an invitation.

use entity::org_invitations;
use oxy_surface_core::audit::{AuditEntry, RequestActor};
use serde_json::json;

/// `org.member.added`: the acceptor is the actor, and the inviter and the
/// invitation are in the metadata, so "who let them in" survives the invitation
/// row being pruned. `before: null` reads as "held nothing here", which tells a
/// grant from a role change.
pub(super) fn member_added(
    actor: &RequestActor,
    invitation: &org_invitations::Model,
) -> AuditEntry {
    AuditEntry::for_request(actor, "org.member.added")
        .org(invitation.org_id)
        .target("user", actor.id.to_string(), actor.label().to_string())
        .change(
            serde_json::Value::Null,
            json!({ "role": invitation.role.as_str() }),
        )
        .metadata(json!({
            "via": "invitation",
            "invitation_id": invitation.id,
            "invited_by": invitation.invited_by,
        }))
}
