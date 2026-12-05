//! `POST /api/admin/partners/grant` — the **atomic** grant-partnership flow.
//!
//! Granting a partnership means: *this existing org may now administer other
//! orgs.* There is no separate partner entity to create — the partner IS the org
//! (see `internal-docs/partner-platform.md` §2), so its name,
//! slug and people all come from the org that already exists.
//!
//! The whole grant is ONE transaction — grant row, ceiling, first client
//! attachment, first partner admin — and its audit rows are written with
//! [`audit::record_in_txn`], so the mutation and its tamper-evident entries
//! commit or roll back together. A grant can no longer land with its "who gave
//! this partner power over my org" audit row silently dropped.

use axum::Json;
use axum::http::StatusCode;
use serde::Deserialize;
use uuid::Uuid;

use super::grant_flow::{self, GrantError};
use super::{CapabilitiesInput, PartnerDetail, db, load_detail};

#[derive(Deserialize)]
pub struct GrantBody {
    /// The org that becomes a partner. It must already exist — a partner is a
    /// real tenant, not a shell.
    pub partner_org_id: Uuid,
    /// The ceiling. Defaults to least privilege.
    pub capabilities: Option<CapabilitiesInput>,
    /// Optional: attach the first client in the same transaction.
    pub first_client_org_id: Option<Uuid>,
    /// Optional: name the partner's own boss. Must already be a member of the
    /// partner org — org invitations cover the not-yet-signed-up case.
    pub partner_admin_email: Option<String>,
}

impl From<GrantError> for StatusCode {
    fn from(e: GrantError) -> Self {
        match e {
            GrantError::BadRequest => StatusCode::BAD_REQUEST,
            GrantError::Forbidden => StatusCode::FORBIDDEN,
            GrantError::NotFound => StatusCode::NOT_FOUND,
            GrantError::Conflict => StatusCode::CONFLICT,
            GrantError::Failed(ctx, e) => {
                tracing::error!("admin/partners: {ctx}: {e}");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }
}

/// Thin transport: parse the body, run [`grant_flow::grant_partnership`], serialize the
/// partner's detail.
pub async fn grant_partnership(
    actor: oxy_surface_core::audit::RequestActor,
    Json(body): Json<GrantBody>,
) -> Result<Json<PartnerDetail>, StatusCode> {
    let db = db().await?;
    grant_flow::grant_partnership(&db, &actor, &body).await?;
    load_detail(&db, body.partner_org_id).await.map(Json)
}
