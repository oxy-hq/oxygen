//! The paywall's refusal, the one request guard that stays here. The role-guard
//! extractors, the org context and its middleware, the staff console's per-app
//! scope fence, partner authorization and the assume-role middleware are
//! `oxy-server-authz`'s (`role_guards`, `org_context`, `app_scope_guard`,
//! `partner_authz`, `assume`) since depth D5, when app-core stopped depending on
//! it; the re-exports that stood here are gone. The paywall's decision is
//! billing's, through `seams::SubscriptionGate`.
//!
//! Went down from `oxy-app`'s `server::api::middlewares` on 2026-11-22 (decompose
//! G2); `oxy-app` re-exports each module at its old path. The staff console's
//! legacy-term guards (`oxy_app_admin_guard`, `oxy_owner_or_app_admin_guard`,
//! `platform_cap_guard`) went to `oxy-server-authz` instead (G2b), where
//! `authz_boundaries` allowlists them by path.

pub mod subscription_guard;
