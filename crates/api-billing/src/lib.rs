//! The weekly custom-app usage report's HTTP surface
//! (`internal-docs/domain-boundaries.md` § The admin split).
//!
//! [`usage_report`]: the console's routes, who gets the report, the delivery
//! and the weekly pass, out of `oxy-app`'s `api::admin::usage_report` (admin
//! split PR 8b). The report's domain half is `oxy-usage-report`, below this
//! crate.
//!
//! The crate is still named for billing, which it also held until billing was
//! removed from the platform (2026-11-30): the Stripe service (`oxy-billing`),
//! the staff Billing queue, the tenant billing routes, the Stripe webhook and
//! the paywall's gate. `internal-docs/legacy-removal.md` § 5 lists what of
//! billing is still in the tree and why.
//!
//! Mounted by the `oxy-server` composition root through two seams:
//!
//! - `SurfaceSeams::admin` ([`admin_sections`]): two sections merged inside
//!   `/api/admin`, ahead of the refusal while acting, behind the gates
//!   `admin::router` gave them in-tree. `oxy-server` applies the staff door,
//!   the refusal and the gate; this crate only names it.
//! - `SurfaceSeams::global_ticks` ([`global_ticks`]): the weekly pass, at
//!   `TickPass::EveryLoop`, which runs it where `router::recovery` called it
//!   inline: once per iteration of the global driver's loop, on every process
//!   that runs the driver, whatever that node claimed.
//!
//! Every route reads or writes Postgres (the report, preference and delivery
//! rows, the staff grants) and sends mail; nothing reads a working copy. The
//! console's FleetOk wildcard places the admin sections, which declare nothing.

// The same headroom every surface crate takes (see
// `crates/server/src/recursion_limit_guard.rs`).
#![recursion_limit = "256"]

pub mod usage_report;

use oxy_app_core::seams::{AdminSection, GlobalTickSeam, TickPass};
use oxy_authz::Action;

/// The staff console's sections this crate hands `oxy-server`, merged inside
/// `/api/admin` before the refusal while acting, each behind the gate
/// `admin::router` gave it in-tree:
///
/// - the report itself and the caller's own switch (`/usage-report`,
///   `/usage-report/email-preference`, `/usage-report/send-to-me`) behind
///   `PlatformOperate`, the capability [`usage_report::delivery::AUDIENCE`]
///   mails, so the mail's link always opens;
/// - who gets it, and switching it off for another person
///   (`/usage-report/recipients*`) behind `PlatformGrants`: the staff list,
///   so the capability that administers staff access.
///
/// Sections, not nests, because that is how they were mounted: a
/// `route_layer` on a router merged inside `admin::router`, which is exactly
/// what `extracted_sections` builds. Neither declares anything: the console's
/// `/{*rest}` FleetOk wildcard places them, as it did. The handlers narrow a
/// bounded grant to the orgs it reaches themselves (`staff::scope`).
///
/// The routers need no router state (domain S1): each is `Router<()>`, lifted
/// into the console's tree here with `.with_state(())`.
pub fn admin_sections() -> Vec<AdminSection> {
    vec![
        AdminSection {
            capability: Action::PlatformOperate,
            routes: usage_report::router().with_state(()),
            decls: Vec::new(),
        },
        AdminSection {
            capability: Action::PlatformGrants,
            routes: usage_report::recipients::router().with_state(()),
            decls: Vec::new(),
        },
    ]
}

/// The weekly custom-app usage report's pass ([`usage_report::job`]), run by
/// the global driver once per iteration of its loop (`TickPass::EveryLoop`):
/// where `router::recovery` called `job::tick` inline before the move, after
/// the pass and the previews sweep, on every process that runs the driver
/// (an `all`/`ide` serve with `OXY_INPROC_GLOBAL_WORKER` on, each `oxy
/// worker`), in both modes and whatever that node claimed.
///
/// Not `TickPass::AfterSchedules`: in the cloud pass that runs only on a node
/// that claimed a workspace, and the report belongs to none — a deployment
/// with no workspace to claim would never write one. The job throttles itself
/// to once per ten minutes per process and claims its work by unique rows, so
/// every driver running it writes one report and sends one mail between them.
/// It reports nothing advanced: it logs its own outcome, as it did.
pub fn global_ticks() -> Vec<GlobalTickSeam> {
    vec![GlobalTickSeam {
        name: "usage_report",
        pass: TickPass::EveryLoop,
        tick: |db, _now| {
            Box::pin(async move {
                usage_report::job::tick(db).await;
                0
            })
        },
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use tower::ServiceExt;

    /// Every path the console calls, by the section that must mount it.
    const REPORT: &[&str] = &[
        "/usage-report",
        "/usage-report/email-preference",
        "/usage-report/send-to-me",
    ];
    const RECIPIENTS: &[&str] = &[
        "/usage-report/recipients",
        "/usage-report/recipients/someone@example.com",
    ];

    /// TRACE, which no route takes: 405 from a mounted path, 404 from an
    /// unmounted one, without running a handler or reaching a database.
    async fn trace(router: &axum::Router, uri: &str) -> StatusCode {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::TRACE)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    /// The two sections `oxy-app`'s `admin::router` merged before the move:
    /// the report behind `PlatformOperate`, its recipients behind
    /// `PlatformGrants` (PR 8b). Each mounts its own paths and not the
    /// other's, and neither declares a placement. A swapped capability, or a
    /// route moved into the other section, would hand the staff list to
    /// whoever reads the report, and every route would still answer.
    ///
    /// The Billing queue was a third section here until billing was removed;
    /// its paths are probed below so a section that brought them back fails.
    #[tokio::test]
    async fn each_section_mounts_its_own_routes_behind_the_capability_it_had() {
        let sections = admin_sections();
        let got: Vec<_> = sections
            .iter()
            .map(|s| (s.capability, s.decls.len()))
            .collect();
        assert_eq!(
            got,
            vec![(Action::PlatformOperate, 0), (Action::PlatformGrants, 0)]
        );
        let paths = [REPORT, RECIPIENTS];
        for (i, section) in sections.iter().enumerate() {
            let router =
                section
                    .routes
                    .clone()
                    .with_state(oxy_app_core::app_state::bare_app_state(
                        oxy_app_core::app_state::BareAppStateParts {
                            authz: oxy_server_authz::enforcer(),
                            compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
                            compile_dispatcher: crate::no_compiles::factory(),
                            monitoring: crate::no_monitoring::adapters(),
                            compiled_revisions: oxy_app_core::app_state::compiled_revisions(),
                            workspace_opener: crate::workspace_ports::workspace_opener(),
                            local_duckdb: crate::workspace_ports::local_duckdb(),
                            feature_flags: crate::workspace_ports::feature_flags(),
                            metric_usage: crate::workspace_ports::metric_usage(),
                            tenancy: crate::workspace_ports::tenancy_membership(),
                            platform_db: crate::workspace_ports::platform_db(),
                        },
                    ));
            for (j, set) in paths.iter().enumerate() {
                let want = if i == j {
                    StatusCode::METHOD_NOT_ALLOWED
                } else {
                    StatusCode::NOT_FOUND
                };
                for path in *set {
                    assert_eq!(
                        trace(&router, path).await,
                        want,
                        "{:?} on {path}",
                        section.capability
                    );
                }
            }
            for path in [
                "/usage-report/",
                "/usage-reportx",
                "/usage-report/recipients/a/b",
                "/orgs",
                "/billing/prices",
                "/orgs/00000000-0000-0000-0000-000000000000/billing/subscription",
            ] {
                assert_eq!(trace(&router, path).await, StatusCode::NOT_FOUND, "{path}");
            }
        }
    }

    /// The pass runs on every iteration of the driver's loop, as the inline
    /// call in `router::recovery` did, and not only on a node that claimed a
    /// workspace.
    #[test]
    fn the_weekly_pass_runs_on_every_loop_of_the_driver() {
        let ticks: Vec<_> = global_ticks().iter().map(|t| (t.name, t.pass)).collect();
        assert_eq!(ticks, vec![("usage_report", TickPass::EveryLoop)]);
    }
}

#[cfg(test)]
#[path = "../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[cfg(test)]
#[path = "../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[cfg(test)]
#[path = "../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
