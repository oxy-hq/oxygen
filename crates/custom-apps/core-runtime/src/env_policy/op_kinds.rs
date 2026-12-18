//! The columns of a host-op registry row (`registry`), each a closed set:
//! the [`Family`] an op arrives on, the manifest [`Capability`] it is
//! behind, what every non-production environment decides for it
//! ([`Staged`]) and how it holds ([`HoldBy`]). The row itself is
//! [`HostOpSpec`].

use super::{Decision, HostOp};
use oxy_shared::custom_apps_planes::Plane;

/// The surface a call arrives on — one per `HostCall` variant, and so per
/// `op_ctx_*` op in the bootstrap. A family with sub-ops (`warehouse`,
/// `storage`, …) carries the sub-op as a string the isolate chose; the
/// registry resolves it to a row, and an unknown one pages as
/// `<family>.other`, never as the string itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Query,
    QueryStream,
    Fetch,
    Semantic,
    Airway,
    Warehouse,
    Tx,
    Oltp,
    Airhouse,
    Storage,
    Secrets,
    Email,
    Notify,
    Org,
    Platform,
    Math,
    Events,
    Apps,
    /// `ctx.oxygen.*` — the platform actions an org admin approved for the
    /// app (`oxy_authz::Action::APP_ACTIONS`), one sub-op per operation.
    Oxygen,
    /// `ctx.llm.*` — one model call on the workspace's own model.
    Llm,
    /// `ctx.tasks.*` — a task for one of the app's own functions, queued.
    Tasks,
}

/// Each family's wire name, in the enum's declaration order (indexed by its discriminant;
/// `wire_names_follow_the_declaration_order` holds the two together).
const FAMILY_WIRE: [&str; 21] = [
    "query",
    "query_stream",
    "fetch",
    "semantic",
    "airway",
    "warehouse",
    "tx",
    "oltp",
    "airhouse",
    "storage",
    "secrets",
    "email",
    "notify",
    "org",
    "platform",
    "math",
    "events",
    "apps",
    "oxygen",
    "llm",
    "tasks",
];

impl Family {
    /// Every family, in registry order.
    pub const ALL: &'static [Family] = &[
        Family::Query,
        Family::QueryStream,
        Family::Fetch,
        Family::Semantic,
        Family::Airway,
        Family::Warehouse,
        Family::Tx,
        Family::Oltp,
        Family::Airhouse,
        Family::Storage,
        Family::Secrets,
        Family::Email,
        Family::Notify,
        Family::Org,
        Family::Platform,
        Family::Math,
        Family::Events,
        Family::Apps,
        Family::Oxygen,
        Family::Llm,
        Family::Tasks,
    ];

    /// The family's wire name: the head of each of its ops' names.
    pub const fn wire(self) -> &'static str {
        FAMILY_WIRE[self as usize]
    }

    /// The family named `wire`, or `None` for a name off the list.
    pub fn from_wire(wire: &str) -> Option<Family> {
        Family::ALL.iter().copied().find(|f| f.wire() == wire)
    }

    /// The fixed name a sub-op off the list pages under: `<family>.other`
    /// for the families whose sub-op the isolate chooses, `other` elsewhere.
    pub const fn other_name(self) -> &'static str {
        match self {
            Family::Warehouse => "warehouse.other",
            Family::Tx => "tx.other",
            Family::Oltp => "oltp.other",
            Family::Airhouse => "airhouse.other",
            Family::Storage => "storage.other",
            Family::Math => "math.other",
            Family::Events => "events.other",
            Family::Apps => "apps.other",
            Family::Tasks => "tasks.other",
            _ => "other",
        }
    }

    /// What the host says to a sub-op off the list. `ctx.storage` names its
    /// surface; the other families say only what was asked.
    pub fn unknown_op_message(self, op: &str) -> String {
        match self {
            Family::Storage => format!("ctx.storage: unknown op '{op}'"),
            _ => format!("unknown op '{op}'"),
        }
    }
}

/// The manifest gate a host op is behind, checked by the broker before the
/// op's implementation runs (`FunctionCapabilities::allows`). Each variant is
/// one key of `GATE_OPS` in the generated `host-contract.gen.ts`
/// (`host_contract_gen`); `cli_capabilities_drift` holds the registry to the struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    /// No manifest gate: every function may ask.
    None,
    /// `secrets.write` — `ctx.secrets.set`.
    SecretsWrite,
    /// `email.send`.
    EmailSend,
    /// `notify` — the declared kinds; the kind named is checked by the op.
    Notify,
    /// `org.read` — `ctx.org.people()`, the org's whole directory.
    OrgRead,
    /// `platform.facts`; the op then also requires an internal org.
    PlatformFacts,
    /// `decisions.enabled` — the three `ctx.math` ops.
    Decisions,
    /// `storage.read`.
    StorageRead,
    /// `storage.write`.
    StorageWrite,
    /// Both: `storage.copy` reads its source and writes its destination.
    StorageReadAndWrite,
    /// `oltp.enabled`, resolved against the app's slug (`WriterCapability`).
    Oltp,
    /// `airhouse.enabled`, resolved the same way.
    Airhouse,
    /// `events.publish` — the bare event names the function may publish.
    Events,
    /// `calls` — the (app, function) pairs the manifest declares under its
    /// top-level `calls`; `ctx.apps.call` and `ctx.apps.send`.
    Calls,
    /// A customer-warehouse write: gated per database the call names
    /// (`destinations` and `customerWarehouseWrites`), by the host's
    /// `check_write_destination`, never at the op level — so the broker
    /// passes it and the host decides.
    WarehouseWrite,
    /// `"oxygen": { "frontline": { "devices": "manage" } }` — and an org
    /// admin's approval, which the host asks after this.
    FrontlineDevices,
    /// `"oxygen": { "sourceUploads": … }` — and an org admin's approval,
    /// which the host asks after this.
    SourceUploads,
    /// `llm.enabled` — `ctx.llm.complete`.
    Llm,
    /// `org.read` again, for `ctx.org.places()` and `ctx.org.assignments()`:
    /// a person's or the system's run reads the whole org with it, and a
    /// frontline device's run only its own location's slice
    /// (`FunctionCapabilities::device_org_read`). A device is refused
    /// [`Capability::OrgRead`], so `people()` stays closed to it. The same
    /// manifest key as `OrgRead`, so it names the same field.
    OrgReadOwnLocation,
}

/// Each capability's `FunctionCapabilities` field, in the enum's declaration order
/// (indexed by its discriminant; `host_fields_follow_the_declaration_order` holds the two
/// together).
const HOST_FIELD: [Option<&str>; 19] = [
    None,
    Some("secrets_write"),
    Some("email_send"),
    Some("notify_kinds"),
    Some("org_read"),
    Some("platform_facts"),
    Some("decisions"),
    Some("storage_read"),
    Some("storage_write"),
    None,
    Some("oltp"),
    Some("airhouse"),
    Some("events"),
    Some("calls"),
    Some("customer_warehouse_writes"),
    Some("frontline_devices"),
    Some("source_uploads"),
    Some("llm"),
    Some("org_read"),
];

impl Capability {
    /// The `FunctionCapabilities` field the gate reads, as `oxyc` and the SDK
    /// name it (`hostField`); `None` for an ungated op.
    pub const fn host_field(self) -> Option<&'static str> {
        HOST_FIELD[self as usize]
    }

    /// Whether an op behind this gate is refused while `field` is not
    /// granted — `storage.copy` answers to both storage fields.
    pub fn reads_field(self, field: &str) -> bool {
        match self {
            Capability::StorageReadAndWrite => matches!(field, "storage_read" | "storage_write"),
            other => other.host_field() == Some(field),
        }
    }
}

/// What every non-production environment decides for an op — staging and
/// each sandbox read one table (`env_policy` module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Staged {
    /// The decision, whatever the org.
    Decided(Decision),
    /// Decided at admission by where the op's plane lands. [`Plane::Oltp`]
    /// decides by its [`OltpHome`](super::OltpHome) (the staging branch, a
    /// sandbox schema on it, or held on production); storage, secrets and
    /// messages by their [`PlaneHomes`](super::PlaneHomes).
    ByHome(Plane),
}

/// How an op outside production is kept from running when the policy holds
/// or refuses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldBy {
    /// By not running: the broker refuses a `Hold` / `Refuse` decision
    /// before the implementation, and notes it in the held-write log under
    /// `plane` and `verb` (`host::env_guard`'s `HeldTarget`).
    Broker { plane: &'static str, verb: Verb },
    /// By a mechanism of the op's own, inside the host, because what is held
    /// depends on what the call names (a database, a statement, a handle) or
    /// the op answers held rather than throwing (`fetch`, `email.send`,
    /// `notify`). The host asks the policy itself; `staging_write_probe`
    /// proves each such op holds.
    Host,
}

/// The verb a broker-held call is logged under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Fixed(&'static str),
    /// The sub-op the call named (`ctx.storage.put` → `put`).
    SubOp,
}

/// One registry row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostOpSpec {
    pub op: HostOp,
    /// The fixed name the op pages under (`HOST_OPS`).
    pub name: &'static str,
    pub family: Family,
    /// The member after the family in the name: the sub-op the isolate names
    /// for a family that has them (`warehouse.insert`), the one member of a
    /// dotted single-op family (`semantic.query`), `None` for a bare name
    /// (`query`, `fetch`, `notify`).
    pub sub_op: Option<&'static str>,
    pub capability: Capability,
    pub staging: Staged,
    pub holds: HoldBy,
}

#[cfg(test)]
mod declaration_order {
    use super::*;

    /// `FAMILY_WIRE` is indexed by the discriminant: `ALL` lists the families in
    /// declaration order, and each one's name reads back as itself.
    #[test]
    fn wire_names_follow_the_declaration_order() {
        assert_eq!(Family::ALL.len(), FAMILY_WIRE.len());
        for (i, f) in Family::ALL.iter().enumerate() {
            assert_eq!(*f as usize, i, "{f:?}");
            assert_eq!(Family::from_wire(f.wire()), Some(*f));
        }
    }

    /// `HOST_FIELD` is indexed by the discriminant: each capability's field, as the
    /// match it replaced answered.
    #[test]
    fn host_fields_follow_the_declaration_order() {
        let expected = [
            (Capability::None, None),
            (Capability::SecretsWrite, Some("secrets_write")),
            (Capability::EmailSend, Some("email_send")),
            (Capability::Notify, Some("notify_kinds")),
            (Capability::OrgRead, Some("org_read")),
            (Capability::PlatformFacts, Some("platform_facts")),
            (Capability::Decisions, Some("decisions")),
            (Capability::StorageRead, Some("storage_read")),
            (Capability::StorageWrite, Some("storage_write")),
            (Capability::StorageReadAndWrite, None),
            (Capability::Oltp, Some("oltp")),
            (Capability::Airhouse, Some("airhouse")),
            (Capability::Events, Some("events")),
            (Capability::Calls, Some("calls")),
            (
                Capability::WarehouseWrite,
                Some("customer_warehouse_writes"),
            ),
            (Capability::FrontlineDevices, Some("frontline_devices")),
            (Capability::SourceUploads, Some("source_uploads")),
            (Capability::Llm, Some("llm")),
            (Capability::OrgReadOwnLocation, Some("org_read")),
        ];
        assert_eq!(expected.len(), HOST_FIELD.len());
        for (i, (c, field)) in expected.into_iter().enumerate() {
            assert_eq!(c as usize, i, "{c:?}");
            assert_eq!(c.host_field(), field, "{c:?}");
        }
    }
}
