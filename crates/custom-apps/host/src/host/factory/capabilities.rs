//! What a function may do: the fail-closed capability gates its manifest
//! entry and its build grant, the same for a route call and a queued run.
//! Read by the host factory from what the surface hands it
//! (custom-apps functions split F3).

use oxy_access::platform_access::PlatformActionSpecs;

use crate::host;

/// The entry the host parses: the runtime's struct with the `oxygen` block
/// typed as `oxy_access`'s platform action specs, so it accepts and rejects
/// what the surface's own reading of it does (functions split F5: the
/// surface's `manifest_entry` names the same type).
pub(super) type FunctionManifestEntry =
    oxy_custom_apps_runtime::function_manifest::FunctionManifestEntry<PlatformActionSpecs>;

/// The platform actions this function asks for (fail-closed: nothing unless a
/// block names exactly what it asks). An org admin's approval is the host's
/// second gate.
fn platform_actions(entry: &FunctionManifestEntry) -> Vec<oxy_authz::Action> {
    entry
        .oxygen
        .as_ref()
        .map(PlatformActionSpecs::actions)
        .unwrap_or_default()
}

/// Platform ceiling for a per-function `ctx.fetch` response cap. Ops-tunable
/// so a tenant with unusually large source documents can be accommodated
/// without a release — mirroring `OXY_CUSTOMER_APPS_STORAGE_MAX_UPLOAD_BYTES`,
/// which the storage path has had all along. The two limits are the same class
/// and it was an accident that only one of them was configurable.
fn fetch_ceiling_bytes() -> u64 {
    const DEFAULT_CEILING: u64 = 100 * 1024 * 1024;
    std::env::var("OXY_CUSTOMER_APPS_FETCH_MAX_BYTES")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_CEILING)
}

/// `None` → the host's built-in default (10 MiB). A declared value is clamped to
/// [`fetch_ceiling_bytes`], so a manifest cannot talk its way past the platform.
fn resolve_fetch_max_bytes(entry: &FunctionManifestEntry) -> Option<u64> {
    entry
        .fetch
        .as_ref()
        .and_then(|f| f.max_response_bytes)
        .filter(|n| *n > 0)
        .map(|n| n.min(fetch_ceiling_bytes()))
}

/// The fail-closed capability gates `entry` grants, the same for a route call
/// and a queued run.
pub(super) fn manifest_capabilities(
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

/// Whether a frontline **device's** run may use `capability` when its
/// function declared it. One exhaustive match with no wildcard: a new
/// capability does not compile until someone decides it for a device.
///
/// Refused, whatever the function declared:
///
/// - `ctx.apps.call` / `ctx.apps.send` (`Calls`): the callee would run for
///   nobody a person can be held to;
/// - `ctx.events.publish`, alone or on a `ctx.oltp.tx` handle (`Events`): a
///   subscriber's run would start from a device;
/// - `ctx.oxygen.*` (`FrontlineDevices`, `SourceUploads`): an org admin
///   approved those for the app acting for a person, and one of them manages
///   the very devices this is;
/// - `ctx.platform.facts` (`PlatformFacts`) and `ctx.org.people()`
///   (`OrgRead`): the deployment's and the org's people are no device's to
///   read;
/// - `ctx.notify` (`Notify`): it addresses the org's people;
/// - `ctx.secrets.set` (`SecretsWrite`): a written secret records who wrote
///   it as a user, and a device id is not one.
///
/// Allowed but narrowed: `ctx.org.places()` and `ctx.org.assignments()`
/// (`OrgReadOwnLocation`) read only the device's own location's slice, and
/// nothing for a device placed nowhere ([`for_the_caller`]).
///
/// Everything else — the app's own `ctx.oltp` / `ctx.airhouse`, storage,
/// fetch, email, the model, decisions, a customer-warehouse write (which a
/// device makes with the Reader default, holding no workspace role) — stays
/// as declared: what the function does with the app's own data is the app's
/// to decide, as for a person's call.
pub(super) fn device_may(capability: oxy_custom_apps_runtime::env_policy::Capability) -> bool {
    use oxy_custom_apps_runtime::env_policy::Capability;
    match capability {
        Capability::None
        | Capability::EmailSend
        | Capability::Decisions
        | Capability::StorageRead
        | Capability::StorageWrite
        | Capability::StorageReadAndWrite
        | Capability::Oltp
        | Capability::Airhouse
        | Capability::WarehouseWrite
        | Capability::Llm
        | Capability::OrgReadOwnLocation => true,
        Capability::SecretsWrite
        | Capability::Notify
        | Capability::OrgRead
        | Capability::PlatformFacts
        | Capability::Events
        | Capability::Calls
        | Capability::FrontlineDevices
        | Capability::SourceUploads => false,
    }
}

/// `caps` as the run's caller may use them: a person's and the system's are
/// the manifest's, unchanged; a device's lose every power [`device_may`]
/// refuses. The broker then refuses each with its ordinary "capability
/// missing" answer. `device_run_withholds_exactly_what_device_may_refuses`
/// sweeps every host op against [`device_may`].
///
/// A device's declared `org.read` becomes [`host::DeviceOrgRead`]: its own
/// `location` (`HostSpec::device_location`), or a refusal when it stands
/// nowhere, never the whole org.
pub(super) fn for_the_caller(
    caps: host::FunctionCapabilities,
    identity_kind: oxy_custom_apps_runtime::function_ctx::CtxIdentityKind,
    location: Option<uuid::Uuid>,
) -> host::FunctionCapabilities {
    use oxy_custom_apps_runtime::env_policy::Capability;
    use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;
    match identity_kind {
        CtxIdentityKind::User | CtxIdentityKind::System => host::FunctionCapabilities {
            // Only a device's run is narrowed; a person's reads by `org_read`.
            device_org_read: host::DeviceOrgRead::Closed,
            ..caps
        },
        CtxIdentityKind::Device => {
            let keep = |c: Capability| device_may(c);
            let device_org_read = if caps.org_read && keep(Capability::OrgReadOwnLocation) {
                location.map_or(host::DeviceOrgRead::Unplaced, host::DeviceOrgRead::At)
            } else {
                host::DeviceOrgRead::Closed
            };
            host::FunctionCapabilities {
                device_org_read,
                secrets_write: kept(keep(Capability::SecretsWrite), caps.secrets_write, false),
                email_send: kept(keep(Capability::EmailSend), caps.email_send, false),
                notify_kinds: kept(keep(Capability::Notify), caps.notify_kinds.clone(), None),
                org_read: kept(keep(Capability::OrgRead), caps.org_read, false),
                platform_facts: kept(keep(Capability::PlatformFacts), caps.platform_facts, false),
                decisions: kept(keep(Capability::Decisions), caps.decisions, false),
                storage_read: kept(keep(Capability::StorageRead), caps.storage_read, false),
                storage_write: kept(keep(Capability::StorageWrite), caps.storage_write, false),
                events: kept(keep(Capability::Events), caps.events.clone(), None),
                events_writer: kept(
                    keep(Capability::Events),
                    caps.events_writer.clone(),
                    host::WriterCapability::Disabled,
                ),
                calls: kept(
                    keep(Capability::Calls),
                    caps.calls.clone(),
                    Default::default(),
                ),
                frontline_devices: kept(
                    keep(Capability::FrontlineDevices),
                    caps.frontline_devices,
                    false,
                ),
                source_uploads: kept(keep(Capability::SourceUploads), caps.source_uploads, false),
                source_upload_pipelines: kept(
                    keep(Capability::SourceUploads),
                    caps.source_upload_pipelines.clone(),
                    Default::default(),
                ),
                llm: kept(keep(Capability::Llm), caps.llm, false),
                ..caps
            }
        }
    }
}

/// What a device's run keeps of one declared power: the declared value when
/// [`device_may`] allows it (`allowed`), `closed` when it refuses. One call per
/// field, so [`for_the_caller`] stays a flat list rather than a branch per power.
fn kept<T>(allowed: bool, declared: T, closed: T) -> T {
    if allowed { declared } else { closed }
}

/// An install's `ctx.oltp`: the store named after its catalog app, never one
/// derived from the install's own slug. No name (the catalog app's slug
/// cannot back one) leaves it closed.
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
        // Narrowed for a device's run by `for_the_caller`; closed here.
        device_org_read: host::DeviceOrgRead::Closed,
        platform_facts: entry.platform_facts(),
        llm: entry.llm_enabled(),
        decisions: entry.decisions(),
        frontline_devices: platform_actions(entry)
            .contains(&oxy_authz::Action::FrontlineDeviceManage),
        source_uploads: platform_actions(entry).contains(&oxy_authz::Action::SourceUploadReport),
        source_upload_pipelines: entry
            .oxygen
            .as_ref()
            .map(oxy_access::platform_access::PlatformActionSpecs::pipelines)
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
        storage_retention: oxy_custom_apps::manifest::retention_policy_from_build_manifest(
            build.manifest_json.as_ref(),
            app.id,
        ),
    }
}

/// The kinds `entry` notifies, each marked critical when the function says so
/// or when the build's notification catalogue gives it the critical level.
fn notify_kinds(
    entry: &FunctionManifestEntry,
    build: &entity::app_builds::Model,
) -> Option<std::collections::BTreeMap<String, bool>> {
    let catalogue =
        oxy_notifications_contracts::catalog::parse::catalogue(build.manifest_json.as_ref());
    entry.notify_kinds().map(|mut kinds| {
        for (kind, critical) in kinds.iter_mut() {
            *critical |= catalogue.kinds.get(kind).and_then(|k| k.level)
                == Some(oxy_notifications_contracts::catalog::model::Level::Critical);
        }
        kinds
    })
}

/// The events the build declares, read only for a function that publishes.
/// Checked when the build was published (`event_store::declared_events`), so a
/// catalogue that does not parse here declares nothing.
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

#[cfg(test)]
#[path = "fetch_cap_tests.rs"]
mod fetch_cap_tests;

#[cfg(test)]
mod device_tests {
    use super::*;
    use oxy_custom_apps_runtime::env_policy::{Capability, HostOp};
    use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;

    /// A function that declared every power there is.
    fn everything() -> host::FunctionCapabilities {
        host::FunctionCapabilities {
            secrets_write: true,
            email_send: true,
            notify_kinds: Some(Default::default()),
            org_read: true,
            platform_facts: true,
            decisions: true,
            storage_read: true,
            storage_write: true,
            oltp: host::WriterCapability::resolve(true, "till"),
            airhouse: host::WriterCapability::resolve(true, "till"),
            events: Some(["sale.recorded".to_string()].into()),
            events_writer: host::WriterCapability::resolve(true, "till"),
            calls: oxy_custom_apps::calls::DeclaredCalls::from_manifest(Some(
                &serde_json::json!({ "calls": { "other": ["fn"] } }),
            ))
            .expect("calls"),
            frontline_devices: true,
            source_uploads: true,
            llm: true,
            ..Default::default()
        }
    }

    /// The powers a device's run loses, and only those: every host op whose
    /// gate reaches past the app's own data is refused, every other op is
    /// left exactly as the manifest declared it. Swept over every op the
    /// broker knows, so a new op is placed by its gate without a decision
    /// being forgotten here.
    /// Where the swept device stands.
    fn store() -> uuid::Uuid {
        uuid::Uuid::from_u128(0x5707e)
    }

    #[test]
    fn device_run_withholds_exactly_what_device_may_refuses() {
        let person = for_the_caller(everything(), CtxIdentityKind::User, None);
        let device = for_the_caller(everything(), CtxIdentityKind::Device, Some(store()));
        for op in HostOp::ALL {
            let capability = op.spec().capability;
            assert_eq!(
                device.allows(capability),
                person.allows(capability) && device_may(capability),
                "{op:?} ({capability:?}) on a device run"
            );
        }
        // Each refused power really was declared, so the sweep proves a
        // refusal and not a manifest that never asked.
        for capability in [
            Capability::Calls,
            Capability::Events,
            Capability::FrontlineDevices,
            Capability::SourceUploads,
            Capability::PlatformFacts,
            Capability::OrgRead,
            Capability::Notify,
            Capability::SecretsWrite,
        ] {
            assert!(!device_may(capability), "{capability:?}");
            assert!(person.allows(capability), "{capability:?} declared");
            assert!(!device.allows(capability), "{capability:?} withheld");
        }
        // The app's own data stays open to it, and the org's places and
        // assignments, narrowed to its own location.
        for capability in [
            Capability::Oltp,
            Capability::Airhouse,
            Capability::OrgReadOwnLocation,
        ] {
            assert!(device.allows(capability), "{capability:?}");
        }
        assert_eq!(device.device_org_read, host::DeviceOrgRead::At(store()));
        assert!(!device.org_read, "never the whole org");
    }

    /// A device's `ctx.org` reads: its own location's, only when the function
    /// declared `org.read`, and refused (not widened) when it stands nowhere.
    #[test]
    fn a_device_reads_its_own_location_of_the_org_and_nothing_else() {
        let undeclared = host::FunctionCapabilities {
            org_read: false,
            ..everything()
        };
        for (caps, location, expected) in [
            (
                everything(),
                Some(store()),
                host::DeviceOrgRead::At(store()),
            ),
            (everything(), None, host::DeviceOrgRead::Unplaced),
            (
                undeclared.clone(),
                Some(store()),
                host::DeviceOrgRead::Closed,
            ),
            (undeclared, None, host::DeviceOrgRead::Closed),
        ] {
            let device = for_the_caller(caps, CtxIdentityKind::Device, location);
            assert_eq!(device.device_org_read, expected, "{location:?}");
            assert!(
                !device.allows(Capability::OrgRead),
                "people() stays refused"
            );
            assert_eq!(
                device.allows(Capability::OrgReadOwnLocation),
                matches!(expected, host::DeviceOrgRead::At(_)),
                "{expected:?}"
            );
            for op in [HostOp::OrgPeople, HostOp::OrgPlaces, HostOp::OrgAssignments] {
                let refused = device.refuse(op);
                let open =
                    op != HostOp::OrgPeople && matches!(expected, host::DeviceOrgRead::At(_));
                assert_eq!(refused.is_ok(), open, "{op:?} with {expected:?}");
                if let Err(e) = refused {
                    assert!(e.to_string().contains("OrgCapabilityMissing"), "{e}");
                }
            }
        }
    }

    /// A person's and the system's `ctx.org` reads are the manifest's, whole
    /// org, never narrowed, whatever location a caller passes; and without
    /// `org.read` all three are refused, a device's slice included.
    #[test]
    fn a_person_reads_the_whole_org_by_org_read_alone() {
        for kind in [CtxIdentityKind::User, CtxIdentityKind::System] {
            let caps = for_the_caller(everything(), kind, Some(store()));
            assert_eq!(caps.device_org_read, host::DeviceOrgRead::Closed);
            for op in [HostOp::OrgPeople, HostOp::OrgPlaces, HostOp::OrgAssignments] {
                assert!(caps.refuse(op).is_ok(), "{op:?}");
            }
            let undeclared = for_the_caller(
                host::FunctionCapabilities {
                    org_read: false,
                    ..everything()
                },
                kind,
                Some(store()),
            );
            for op in [HostOp::OrgPeople, HostOp::OrgPlaces, HostOp::OrgAssignments] {
                assert!(undeclared.refuse(op).is_err(), "{op:?}");
            }
        }
    }

    /// A schedule and a person keep what they declared.
    #[test]
    fn a_person_and_the_system_keep_what_they_declared() {
        for kind in [CtxIdentityKind::User, CtxIdentityKind::System] {
            let caps = for_the_caller(everything(), kind, None);
            assert!(caps.allows(Capability::Calls) && caps.allows(Capability::Events));
        }
    }
}
