//! An enrolled kiosk — the device a frontline PIN may be entered on.
//!
//! Two lifetimes in one row. Before binding, `enrol_token_hash` and
//! `enrol_expires_at` hold a one-time link an org admin hands to the tablet;
//! after, `secret_hash` holds the long-lived credential the browser carries in
//! the `oxy_kiosk` cookie and the token columns are NULL — until an admin asks
//! for a re-enrol link, which puts a token on a bound row; binding it replaces
//! `secret_hash` and clears the token again. `revoked_at` is how a
//! lost tablet is switched off; the row stays, because which kiosk a shift was
//! signed in on is part of the audit trail. See the migration and
//! `internal-docs/frontline-identity.md`.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Eq, Serialize, Deserialize)]
#[sea_orm(table_name = "org_kiosk_devices")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub org_id: Uuid,
    /// The admin's label — "Front counter", "Drive-thru iPad".
    pub name: String,
    /// The app this kiosk was enrolled for, if the admin named one. The login
    /// page sends a signed-in worker here when no `return_to` was given.
    pub return_to: Option<String>,
    /// SHA-256 of the one-time enrol token; NULL once bound or never issued,
    /// and set on a bound row only while a re-enrol link is outstanding.
    pub enrol_token_hash: Option<String>,
    pub enrol_expires_at: Option<DateTimeWithTimeZone>,
    /// SHA-256 of the device secret the cookie carries; NULL until bound.
    pub secret_hash: Option<String>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTimeWithTimeZone,
    pub bound_at: Option<DateTimeWithTimeZone>,
    pub last_seen_at: Option<DateTimeWithTimeZone>,
    pub revoked_at: Option<DateTimeWithTimeZone>,
    /// Where the tablet sits. A physical object has a place; the login page
    /// names it, and the crew roster is narrowed to it.
    pub location_id: Option<Uuid>,
    /// Seconds of inactivity after which the app signs the shift session out.
    /// NULL is "the default" (`frontline_devices::DEFAULT_IDLE_TIMEOUT_SECONDS`)
    /// rather than "no timeout", so existing kiosks acquire the behaviour with
    /// no backfill. The platform only carries the number — the countdown runs
    /// in the custom app.
    pub idle_timeout_seconds: Option<i32>,
    /// The device's public key: base64url (no padding) of the DER
    /// `SubjectPublicKeyInfo` of an ECDSA P-256 key the device generated and
    /// keeps. Set at bind when the client sends one, replaced by a re-enrol
    /// bind, cleared by a bind that sends none. NULL: the device has no key,
    /// so it gets no device token (`oxy_authn::frontline_device_key`).
    pub public_key: Option<String>,
    /// base64url (no padding) of the SHA-256 of the key's DER bytes.
    pub key_id: Option<String>,
    /// `ES256` (ECDSA P-256 with SHA-256), the only one accepted.
    pub key_alg: Option<String>,
    /// When the key was bound. The four key columns are all set or all NULL:
    /// the bind writes them together, and the mint reads a partial key as none
    /// (`frontline_device_proof`). No CHECK holds it yet (see the migration).
    pub key_bound_at: Option<DateTimeWithTimeZone>,
}

impl ActiveModelBehavior for ActiveModel {}
