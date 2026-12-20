//! `GET /api/admin/access/catalog` — what the model says about itself: each staff
//! role, each capability, and what kind of thing each action is asked of.
//!
//! Static data read off `oxy-authz`'s own enums, so the page that lists it cannot
//! drift from the code that decides. Behind the staff door only: any staff may read
//! what a role means.

use axum::{Json, Router, routing::get};
use oxy_authz::{Action, Cap, PlatformRole};
use serde::Serialize;

pub fn router() -> Router {
    Router::new().route("/access/catalog", get(catalog))
}

#[derive(Serialize)]
pub struct RoleEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub grantable: bool,
    pub capabilities: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct CapabilityEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    /// A partner may hold it (the first eight).
    pub partner: bool,
}

#[derive(Serialize)]
pub struct ActionEntry {
    pub id: &'static str,
    pub target: &'static str,
}

#[derive(Serialize)]
pub struct Catalog {
    pub roles: Vec<RoleEntry>,
    pub capabilities: Vec<CapabilityEntry>,
    pub actions: Vec<ActionEntry>,
}

pub fn build() -> Catalog {
    Catalog {
        roles: PlatformRole::ALL
            .into_iter()
            .map(|role| RoleEntry {
                id: role.as_str(),
                label: role.label(),
                summary: role.summary(),
                grantable: role.is_grantable(),
                capabilities: role.caps().into_iter().map(Cap::as_str).collect(),
            })
            .collect(),
        capabilities: Cap::ALL
            .into_iter()
            .map(|cap| CapabilityEntry {
                id: cap.as_str(),
                label: cap.label(),
                summary: cap.summary(),
                partner: cap.partner_grantable(),
            })
            .collect(),
        actions: Action::ALL
            .into_iter()
            .map(|action| ActionEntry {
                id: action.id(),
                target: action.target().as_str(),
            })
            .collect(),
    }
}

pub async fn catalog() -> Json<Catalog> {
    Json(build())
}
