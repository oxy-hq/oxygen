//! Airhouse Admin API HTTP client.
//!
//! Wraps the `/admin/v1/{tenants,users,service-accounts,tenants/.../tokens}`
//! endpoints exposed by an Airhouse deployment. Used by the tenant +
//! per-user provisioners and the SA-backed token broker.

mod client;
mod error;
pub mod limits;
pub mod maintenance;
mod types;

pub use client::{AirhouseAdminClient, Capabilities, MintClaims};
pub use error::AirhouseError;
pub use types::{
    CatalogIndexState, CatalogIndexesResponse, CreatedServiceAccount, EphemeralCredential,
    ServiceAccountRecord, TenantRecord, TokenAuth, UserRecord, UserRole,
};
