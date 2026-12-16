//! Every column the re-seal walks, and how each frames and binds its value.

use entity::platform_db::binding::Binding;
use uuid::Uuid;

/// How a column frames its sealed bytes.
#[derive(Clone, Copy)]
pub(super) enum Framing {
    /// `secrets.encrypted_value`, `TEXT`: the envelope in base64, bound to its
    /// project and name when it starts `v2:` (`super::super::binding`).
    WorkspaceSecret,
    /// `org_secrets.ciphertext`, `BYTEA`: the envelope, bound to its org and
    /// name when `key_version` is 2.
    OrgSecret,
    /// A bare envelope; the AES-GCM tag tells bound from unbound
    /// (`entity::platform_db::binding`).
    Envelope(Bind),
    /// One version byte, then the envelope (`oxy_cameras::secrets`): `0x01`
    /// bound to nothing, `0x02` bound to the row.
    Versioned(Bind),
}

/// The [`Binding`] constructor of a column, by what it takes from the row.
#[derive(Clone, Copy)]
pub(super) enum Bind {
    /// The row's scope id alone.
    Row(fn(Uuid) -> Binding),
    /// The row's scope id and its label (a role name).
    Role(fn(Uuid, &str) -> Binding),
}

impl Bind {
    pub(super) fn binding(self, scope: Uuid, label: Option<&str>) -> Binding {
        match self {
            Bind::Row(bind) => bind(scope),
            Bind::Role(bind) => bind(scope, label.unwrap_or_default()),
        }
    }
}

/// One sealed column. Every name is a constant of this file, so the SQL built
/// from them is fixed text.
pub(super) struct Column {
    pub table: &'static str,
    pub column: &'static str,
    /// The row's primary key, a `uuid`: the order the pages walk in.
    pub key: &'static str,
    /// The `uuid` column the value is bound to (the key itself for some).
    pub scope: &'static str,
    /// The text column the value is also bound to: the secret's or the
    /// role's name.
    pub label: Option<&'static str>,
    pub framing: Framing,
}

impl Column {
    /// `table.column`, as the report and the log name it.
    pub(super) fn name(&self) -> String {
        format!("{}.{}", self.table, self.column)
    }
}

const fn envelope(
    table: &'static str,
    column: &'static str,
    scope: &'static str,
    bind: fn(Uuid) -> Binding,
) -> Column {
    Column {
        table,
        column,
        key: "id",
        scope,
        label: None,
        framing: Framing::Envelope(Bind::Row(bind)),
    }
}

const fn role(table: &'static str, scope: &'static str, bind: fn(Uuid, &str) -> Binding) -> Column {
    Column {
        table,
        column: "password_ciphertext",
        key: "id",
        scope,
        label: Some("role_name"),
        framing: Framing::Envelope(Bind::Role(bind)),
    }
}

/// Every column sealed with the master key, in the order the re-seal walks
/// them. A table that does not exist here (its migrator never ran) is skipped.
/// Matches the binding tables in `super::super::binding` and
/// `entity::platform_db::binding`.
pub(super) const COLUMNS: &[Column] = &[
    Column {
        table: "secrets",
        column: "encrypted_value",
        key: "id",
        scope: "project_id",
        label: Some("name"),
        framing: Framing::WorkspaceSecret,
    },
    Column {
        table: "org_secrets",
        column: "ciphertext",
        key: "id",
        scope: "org_id",
        label: Some("name"),
        framing: Framing::OrgSecret,
    },
    envelope(
        "airhouse_tenants",
        "bearer_ciphertext",
        "workspace_id",
        Binding::airhouse_bearer,
    ),
    envelope(
        "oltp_tenants",
        "owner_password_ciphertext",
        "id",
        Binding::oltp_tenant_owner,
    ),
    envelope(
        "oltp_tenants",
        "analyst_password_ciphertext",
        "id",
        Binding::oltp_tenant_analyst,
    ),
    role("oltp_roles", "tenant_row_id", Binding::oltp_role),
    envelope(
        "oltp_branches",
        "owner_password_ciphertext",
        "id",
        Binding::oltp_branch_owner,
    ),
    role(
        "oltp_branch_roles",
        "branch_row_id",
        Binding::oltp_branch_role,
    ),
    envelope(
        "oltp_env_branches",
        "owner_password_ciphertext",
        "id",
        Binding::oltp_env_branch_owner,
    ),
    role(
        "oltp_env_branch_roles",
        "env_branch_row_id",
        Binding::oltp_env_branch_role,
    ),
    Column {
        table: "device_registry",
        column: "device_secret",
        key: "device_id",
        scope: "device_id",
        label: None,
        framing: Framing::Versioned(Bind::Row(Binding::camera_device_secret)),
    },
];
