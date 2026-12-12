//! The Oxy Functions host (custom-apps functions split F5, out of
//! `oxy-api-custom-apps-functions`): the `ctx.*` bindings a function's isolate
//! calls, the audit every data-plane write is recorded as, and
//! [`host::factory::ProjectFunctionHostFactory`], the one implementation of
//! the `FunctionHostFactory` port (`oxy_custom_apps_runtime::function_host_factory`).
//!
//! An adapter with no routes. It names no other custom-apps adapter, and none
//! names it: `oxy-server` builds it and wires it in,
//!
//! - as the factory the functions surface builds every run's host through
//!   (`run_hosts::Hosts`), over [`host::HostPorts`];
//! - as the `HeldLog` the agent piece records a held call through
//!   ([`staging_held`]);
//! - under the console's `AppDataStores` ([`host::writer_connection`]).
//!
//! The isolate reaches a host only as a `FunctionHost`.

// The host's futures exceed the default type-layout query depth of 128, as
// they did in `oxy-api-custom-apps-functions`.
#![recursion_limit = "256"]

/// Drift guard: `oxyc`'s copy of the capability gates
/// (`sdk/cli/src/publish/capabilities.ts`) names exactly the fields of
/// `FunctionCapabilities`. Text scans of `host.rs` and the TypeScript.
#[cfg(test)]
mod cli_capabilities_drift;
/// The audit record for every data-plane write a function makes (session
/// tag, statement trailer, `audit_events` row).
pub(crate) mod data_audit;
pub mod host;
/// Renders `host-contract.gen.ts` (the op list, gates, limits and dialect facts
/// the SDK and `oxyc` copy) from the host's compiled values and fails when the
/// committed file is stale.
/// The policy it reads is `oxy_custom_apps_runtime::env_policy` (custom-apps split B2b).
#[cfg(test)]
mod host_contract_gen;
/// The ports every function host carries (`host::HostPorts`).
mod host_ports;
/// The org directory `ctx.org.*` reads (out of the `serve` group with
/// custom-apps split B5: the host is its one caller).
pub mod org_directory;
/// Drift guard: `@oxy-hq/sdk/testing`'s copy of the host's refusal words,
/// absent globals and fetch rules (`sdk/typescript/src/testing/host-contract.ts`)
/// says what the host says. Same shape as `cli_capabilities_drift`: text scans,
/// no database.
#[cfg(test)]
mod sdk_testing_drift;
/// Whether an invocation reads a branch, so may not start production work.
mod staged_invocation;
/// The one `app.staging.held` writer: the function host's held log, and the
/// agent piece through the `HeldLog` port (out of the `environments` group
/// with custom-apps split C6-prep).
pub mod staging_held;
/// Per-invocation registry of open `ctx.tx()` transactions.
mod tx;
/// Which warehouses `ctx.warehouse.upsert` can reach, refused by name.
mod upsert_support;
/// The audit entries a custom app's writes and held calls are recorded as
/// (out of the `serve` group with custom-apps split B5).
pub mod write_record_audit;

/// The deployment's master key, which seals secrets at rest and from which
/// the provenance MACs' per-org keys derive (`oxy_custom_apps_data::events::
/// provenance`, `oltp_changes::provenance`): read here and handed to them, so
/// the domain names no platform crate (domain CA7). The host reads it for
/// `ctx.events` publish and `ctx.oltp` signing; the functions surface reads
/// its own for the read plane's etags (custom-apps functions split F5).
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}
