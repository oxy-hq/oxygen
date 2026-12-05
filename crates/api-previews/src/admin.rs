//! The staff console's share of the previews surface: the compile boundary's
//! operator face (`/api/admin/compiles/*`), out of `oxy-app`'s
//! `api::admin::compiles` in the admin split (PR 6).
//!
//! It is an [`AdminNest`], not an `AdminSection`: its guards answer every
//! path it mounts, a wrong method included, as they did when `oxy-app` nested
//! it itself (a path the tree does not match is the outer router's 404).
//! `oxy-app` applies them; this crate only names the capability.

pub mod compiles;

use oxy_authz::Action;
use oxy_compile::CompileHost;
use oxy_surface_core::pods::role_manifest::RouteRole;
use oxy_surface_core::seams::AdminNest;

/// The compile operator surface, nested at `/api/admin/compiles` behind the
/// staff door, the refusal while acting and `PlatformOperate` — compile history
/// is platform machinery. FleetOk: every handler reads or writes Postgres rows
/// (the revisions tables and the task queue); a working-copy compile is queued
/// only where this process owns one.
///
/// `compile` is the one piece of router state its handlers take (domain S1),
/// applied here; `oxy-server` copies it out of `AppState::compile_host` at the
/// mount (`state_seams`).
pub fn admin_nests(compile: CompileHost) -> Vec<AdminNest> {
    vec![AdminNest {
        prefix: "/compiles",
        capability: Action::PlatformOperate,
        reach: oxy_surface_core::seams::SectionReach::PerOrg,
        routes: compiles::router().with_state::<()>(compile).with_state(()),
        role: RouteRole::FleetOk,
        why: "the compile operator surface reads the revisions tables",
    }]
}
