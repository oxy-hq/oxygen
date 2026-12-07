//! Customer-owned domains for a custom app, over HTTP: the sign-in handoff plus
//! the TLS edge's question ([`handoff`]; the staff console's routes are
//! `crate::custom_domains_admin`). The rules live in `oxy_custom_apps::custom_domains`; how a
//! request on such a domain reaches its app is `oxy_host_dispatch::custom_domain_host`,
//! and the `DomainRoutes` port over it arrives in router state from `oxy-server`.
//! Operator guide: `internal-docs/customer-apps.md` § Custom domains.

pub mod handoff;
