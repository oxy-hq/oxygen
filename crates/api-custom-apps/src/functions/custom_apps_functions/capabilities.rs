//! What a function may do: the fail-closed capability gates its manifest
//! entry and its build grant, the same for a route call and a queued run.
//! Split out of `custom_apps_functions/mod.rs` so that file stops growing.

use super::manifest_entry::ManifestEntryExt;
use super::*;

/// The fail-closed capability gates `entry` grants, the same for a route call
/// and a queued run.
#[cfg(feature = "custom-app-functions")]
fn manifest_capabilities(
    entry: &FunctionManifestEntry,
    app: &entity::apps::Model,
    build: &entity::app_builds::Model,
    install_store: Option<&str>,
) -> host::FunctionCapabilities {
    let declared = declared_capabilities(entry, app, build);
    if oxy_custom_apps::source::is_catalog_install(app) {
        let oltp = install_oltp(entry.oltp_enabled(), install_store);
        return withheld_from_an_install(declared, oltp);
    }
    declared
}

#[cfg(feature = "custom-app-functions")]
impl pipeline::PreparedRun {
    /// [`manifest_capabilities`] for the run this prepared.
    pub(super) fn capabilities(
        &self,
        entry: &FunctionManifestEntry,
        app: &entity::apps::Model,
    ) -> host::FunctionCapabilities {
        manifest_capabilities(entry, app, &self.build, self.install_store.as_deref())
    }
}

/// An install's `ctx.oltp`: the store named after its catalog app, never one
/// derived from the install's own slug. No name (the catalog app's slug
/// cannot back one) leaves it closed.
#[cfg(feature = "custom-app-functions")]
fn install_oltp(enabled: bool, install_store: Option<&str>) -> host::WriterCapability {
    match install_store {
        Some(writer) if enabled => host::WriterCapability::Enabled {
            writer: writer.to_string(),
        },
        _ => host::WriterCapability::Disabled,
    }
}

/// `caps` with `oltp`, the install's own store, and less every writer an
/// install has no home for yet, marked as an install's so the broker refuses
/// what no manifest key names (`ctx.airway.run`). A function that declares
/// such a writer is refused before it runs (`install_gate`); this covers what
/// the build declares for all its functions (`calls`, `oltpChanges`), and keeps
/// a writer from ever being derived from an install's slug.
#[cfg(feature = "custom-app-functions")]
fn withheld_from_an_install(
    caps: host::FunctionCapabilities,
    oltp: host::WriterCapability,
) -> host::FunctionCapabilities {
    host::FunctionCapabilities {
        oltp,
        oltp_changes: false,
        airhouse: host::WriterCapability::Disabled,
        events: None,
        events_writer: host::WriterCapability::Disabled,
        calls: Default::default(),
        catalog_install: true,
        ..caps
    }
}

/// What `entry` and `build` declare, the gates derived from the app's slug.
#[cfg(feature = "custom-app-functions")]
fn declared_capabilities(
    entry: &FunctionManifestEntry,
    app: &entity::apps::Model,
    build: &entity::app_builds::Model,
) -> host::FunctionCapabilities {
    let publishes = entry.publishes();
    // Declared by the build (top-level `calls`), for every function of the app;
    // checked when the build was published, so one that does not parse here
    // declares nothing.
    let calls = oxy_custom_apps::calls::DeclaredCalls::from_manifest(build.manifest_json.as_ref())
        .unwrap_or_default();
    host::FunctionCapabilities {
        secrets_write: entry.secrets_write(),
        email_send: entry.email_send(),
        notify_kinds: notify_kinds(entry, build),
        org_read: entry.org_read(),
        platform_facts: entry.platform_facts(),
        decisions: entry.decisions(),
        frontline_devices: entry
            .platform_actions()
            .contains(&oxy_authz::Action::FrontlineDeviceManage),
        source_uploads: entry
            .platform_actions()
            .contains(&oxy_authz::Action::SourceUploadReport),
        source_upload_pipelines: entry
            .oxygen
            .as_ref()
            .map(oxy_custom_apps::platform_access::PlatformActionSpecs::pipelines)
            .unwrap_or_default(),
        storage_read: entry.storage_read(),
        storage_write: entry.storage_write(),
        // DERIVED from the invoking app's slug, gated by the manifest — never
        // named by the manifest, so one app cannot reach another's schema.
        // A slug that can't back a schema is a distinct fail-closed reason so
        // the host diagnoses it as such, not as "capability missing".
        oltp: host::WriterCapability::resolve(entry.oltp_enabled(), &app.slug),
        // Declared by the build (top-level `oltpChanges`), for every function
        // of the app: a production `ctx.oltp` transaction is then signed,
        // flag or not (`oltp_changes::signs` says why).
        oltp_changes: oxy_custom_apps_data::oltp_changes::signs(build.manifest_json.as_ref()),
        airhouse: host::WriterCapability::resolve(entry.airhouse_enabled(), &app.slug),
        events: (!publishes.is_empty()).then(|| publishes.iter().cloned().collect()),
        // A send is written as the app's events writer too.
        events_writer: host::WriterCapability::resolve(
            !publishes.is_empty() || !calls.is_empty(),
            &app.slug,
        ),
        calls,
        event_catalog: event_catalog_for(publishes.is_empty(), build),
        customer_warehouse_writes: entry.customer_warehouse_writes(),
        fetch_max_bytes: resolve_fetch_max_bytes(entry),
        // An install's are marked by `withheld_from_an_install`.
        catalog_install: false,
        read_only: entry.read_only(),
        storage_retention: crate::custom_apps_manifest::retention_policy_from_build_manifest(
            build.manifest_json.as_ref(),
            app.id,
        ),
    }
}

/// The kinds `entry` notifies, each marked critical when the function says so
/// or when the build's notification catalogue gives it the critical level.
#[cfg(feature = "custom-app-functions")]
fn notify_kinds(
    entry: &FunctionManifestEntry,
    build: &entity::app_builds::Model,
) -> Option<std::collections::BTreeMap<String, bool>> {
    let catalogue = oxy_notifications::catalog::parse::catalogue(build.manifest_json.as_ref());
    entry.notify_kinds().map(|mut kinds| {
        for (kind, critical) in kinds.iter_mut() {
            *critical |= catalogue.kinds.get(kind).and_then(|k| k.level)
                == Some(oxy_notifications::catalog::model::Level::Critical);
        }
        kinds
    })
}

/// The events the build declares, read only for a function that publishes.
/// Checked when the build was published (`event_store::declared_events`), so a
/// catalogue that does not parse here declares nothing.
#[cfg(feature = "custom-app-functions")]
fn event_catalog_for(
    publishes_nothing: bool,
    build: &entity::app_builds::Model,
) -> oxy_custom_apps_data::events::catalog::EventCatalog {
    if publishes_nothing {
        return Default::default();
    }
    oxy_custom_apps_data::events::catalog::EventCatalog::from_manifest(build.manifest_json.as_ref())
        .unwrap_or_default()
}
