//! Authentication for Oxy: who the caller is.
//!
//! Authorization (what the caller may do) is not here: it lives in `oxy-authz`.
//!
//! This crate provides:
//! - User authentication (built-in and external providers)
//! - API token management (`token`: format, storage, dispatch)
//! - Authentication middleware (resolves the caller and attaches it to the request)
//! - JWT token handling

pub mod api_key_infra;
pub mod app_publish_token_domain;
pub mod authenticator;
pub mod built_in;
pub mod caller_parts;
pub mod constants;
pub mod extractor;
pub mod frontline;
pub mod frontline_device_key;
pub mod frontline_device_token;
/// The kernel authentication ports (`oxy_authz::{RequestAuthenticator, TokenFacts}`)
/// over this crate, which every surface hands the custom-app gate (Q1 P2).
pub mod gate_authn;
pub mod github_oidc;
pub mod middleware;
pub mod ports;
pub mod session_authn;
pub mod session_key;
pub mod token;
pub mod token_extend;
pub mod types;
pub mod user;
pub mod workload_identity;

// Re-export commonly used items
pub use api_key_infra::*;
pub use app_publish_token_domain::*;
pub use authenticator::*;
pub use built_in::*;
pub use caller_parts::{attach_user, request_principal};
pub use extractor::*;
pub use middleware::*;
pub use token_extend::*;
pub use types::*;
pub use user::*;
