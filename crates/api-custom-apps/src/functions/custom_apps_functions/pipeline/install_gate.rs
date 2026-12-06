//! What a catalog install's function may not do yet
//! (`internal-docs/catalog-apps.md` §2).
//!
//! A route call to an install runs its catalog app's production build
//! (`env_resolve::resolve_function_environment_cached`), as the installing
//! org: its workspace, its storage silo, its members. Two powers an install
//! has as any app does:
//!
//! - **`ctx.oltp`**, in a store named after the catalog app
//!   (`oxy_oltp::catalog_writer::catalog_writer_name`), the same name in every org.
//!   An operator provisions it; until then a function that uses it answers
//!   `install_not_ready` (§2.6). Once it exists the catalog build's
//!   migrations are applied, and every production release of the catalog app
//!   applies them again to each install (`custom_apps_migrations::install`).
//! - **`org.read`**, the org's people, places and assignments, scoped to the
//!   install's audience. Only Oxy lists and installs catalog apps (§2.5).
//!
//! Others need more than that, and an install has none of them yet:
//!
//! - **More data homes.** `ctx.airhouse`, warehouse writes and events are
//!   written under schemas no install has.
//! - **An admin's approval.** Notifying people, sending email, platform facts
//!   and actions, and writing secrets are approved per install at install
//!   time (§2.4), which does not exist yet.
//!
//! A function that declares any of them is refused before it runs, naming the
//! first, rather than run with the power quietly missing. `ctx.airway.run` has
//! no manifest key, so the broker refuses it when called ([`refuse_op`]), for
//! a run marked as an install's (`FunctionCapabilities::catalog_install`): an
//! Airway run is production ELT in the installing org that nobody there
//! approved. What is left (reads through `ctx.query`, `ctx.warehouse.query`
//! and the semantic layer, `ctx.fetch`, `ctx.storage`, `ctx.env`) is the
//! installing org's own already.

use super::super::manifest_entry::ManifestEntryExt;
use super::FunctionManifestEntry;

/// The manifest key of the first power `entry` declares that an install
/// cannot have yet, or `None` when it declares none.
pub(super) fn lacks(entry: &FunctionManifestEntry) -> Option<&'static str> {
    [
        (entry.airhouse_enabled(), "airhouse"),
        (!entry.write_destinations().is_empty(), "destinations"),
        (
            !entry.customer_warehouse_writes().is_empty(),
            "customerWarehouseWrites",
        ),
        (!entry.publishes().is_empty(), "events"),
        (entry.secrets_write(), "secrets"),
        (entry.notify_kinds().is_some(), "notify"),
        (entry.email_send(), "email"),
        (entry.platform_facts(), "platform"),
        (!entry.platform_actions().is_empty(), "oxygen"),
    ]
    .into_iter()
    .find_map(|(declared, key)| declared.then_some(key))
}

/// The code of a call to an install whose store an operator has not
/// provisioned yet (`503`, §2.6); the app shows it as "being set up".
pub(super) const NOT_READY_CODE: &str = "install_not_ready";
/// What that call answers, for whoever opened the app.
pub(super) const NOT_READY_MESSAGE: &str = "This app is still being set up for your organization.";

/// The answer to a refused call: `409`, code `catalog_install`, the code a
/// publish to an install is refused with.
pub(super) fn refused_message(function_name: &str, power: &str) -> String {
    format!(
        "function '{function_name}' declares `{power}`, which an installed catalog app \
         cannot use yet: an install has no such data home or approved power of its own"
    )
}

/// The broker's refusal of an op a catalog install's run cannot make and no
/// manifest key names: `ctx.airway.run`, which would start production ELT in
/// the installing org that no admin there approved. An environment refusal,
/// classified and never paged, before the host or the queue sees the call.
#[cfg(feature = "custom-app-functions")]
pub(in crate::functions::custom_apps_functions) fn refuse_op(
    catalog_install: bool,
    op: oxy_custom_apps_runtime::env_policy::HostOp,
) -> Result<(), crate::custom_apps_functions::host_error::HostError> {
    use oxy_custom_apps_runtime::env_policy::HostOp;
    if !catalog_install || op != HostOp::AirwayRun {
        return Ok(());
    }
    Err(
        crate::custom_apps_functions::host_error::HostError::refused(
            "EnvironmentRefused: ctx.airway.run is not available to an installed catalog app: \
         it would start an Airway run in the installing org, which no admin there has approved",
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(json: serde_json::Value) -> FunctionManifestEntry {
        serde_json::from_value(json).expect("entry")
    }

    #[test]
    fn a_function_with_no_powers_runs() {
        assert_eq!(lacks(&entry(serde_json::json!({ "route": true }))), None);
        assert_eq!(
            lacks(&entry(serde_json::json!({
                "route": true,
                "storage": { "read": true, "write": true },
                "fetch": { "maxResponseBytes": 1024 }
            }))),
            None
        );
    }

    #[test]
    fn its_own_store_and_the_org_directory_run() {
        assert_eq!(
            lacks(&entry(serde_json::json!({
                "route": true,
                "oltp": { "enabled": true },
                "org": { "read": true }
            }))),
            None
        );
    }

    #[test]
    fn a_data_home_or_an_approved_power_is_named() {
        for (json, key) in [
            (
                serde_json::json!({ "airhouse": { "enabled": true } }),
                "airhouse",
            ),
            (
                serde_json::json!({ "destinations": ["db"] }),
                "destinations",
            ),
            (
                serde_json::json!({ "events": { "publish": ["x.done"] } }),
                "events",
            ),
            (
                serde_json::json!({ "secrets": { "write": true } }),
                "secrets",
            ),
            (
                serde_json::json!({ "notify": { "kinds": { "late": {} } } }),
                "notify",
            ),
        ] {
            assert_eq!(lacks(&entry(json.clone())), Some(key), "{json}");
        }
    }
}
