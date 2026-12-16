//! What the re-seal does with one stored value: the rule, apart from the
//! database.

use oxy_shared::errors::OxyError;
use uuid::Uuid;

use super::columns::{Bind, Framing};
use crate::secrets::binding::{
    self, ORG_BOUND_VERSION, ORG_UNBOUND_VERSION, WORKSPACE_BOUND_PREFIX,
};
use crate::secrets::envelope;

/// A camera device secret's version bytes (`oxy_cameras::secrets`, which this
/// crate cannot name): the envelope bound to nothing, and bound to its row.
const DEVICE_UNBOUND: u8 = 0x01;
const DEVICE_BOUND: u8 = 0x02;

/// One row as the re-seal reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stored {
    /// The row's primary key.
    pub id: Uuid,
    /// The stored value: the text's bytes for a workspace secret.
    pub value: Vec<u8>,
    /// What the value is bound to: a project, an org, a workspace, an OLTP
    /// tenant, branch or environment-branch row, or a device.
    pub scope: Uuid,
    /// The secret's or the role's name, for the columns bound to one.
    pub label: Option<String>,
    /// `org_secrets.key_version`.
    pub version: Option<i16>,
}

/// The bound value to store in place of the unbound one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Resealed {
    /// The text's bytes for a workspace secret.
    pub value: Vec<u8>,
    /// The new `org_secrets.key_version`.
    pub version: Option<i16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Unbound and opens: store this instead, if the row still holds what was
    /// read.
    Reseal(Resealed),
    /// Already bound to this row, and opens as it.
    AlreadyBound,
    /// Opens neither unbound nor bound to this row: left alone, counted.
    DoesNotOpen,
}

/// Decide for `row` of a column framed `framing`, under `key`. `Err` only when
/// sealing itself fails, which no row's contents can cause.
pub(super) fn decide(key: &[u8; 32], framing: Framing, row: &Stored) -> Result<Decision, OxyError> {
    match framing {
        Framing::WorkspaceSecret => workspace_secret(key, row),
        Framing::OrgSecret => org_secret(key, row),
        Framing::Envelope(bind) => envelope_value(key, bind, row, &row.value),
        Framing::Versioned(bind) => match row.value.split_first() {
            Some((&DEVICE_UNBOUND, rest)) => {
                envelope_value(key, bind, row, rest).map(|d| d.map_value(prefix(DEVICE_BOUND)))
            }
            Some((&DEVICE_BOUND, rest)) => {
                let aad = bind.binding(row.scope, row.label.as_deref());
                Ok(already_bound_if(
                    envelope::open_bound_with_key(key, rest, aad.associated_data()).is_ok(),
                ))
            }
            _ => Ok(Decision::DoesNotOpen),
        },
    }
}

impl Decision {
    fn map_value(self, f: impl FnOnce(Vec<u8>) -> Vec<u8>) -> Self {
        match self {
            Decision::Reseal(Resealed { value, version }) => Decision::Reseal(Resealed {
                value: f(value),
                version,
            }),
            other => other,
        }
    }
}

fn prefix(byte: u8) -> impl FnOnce(Vec<u8>) -> Vec<u8> {
    move |blob| {
        let mut framed = Vec::with_capacity(blob.len() + 1);
        framed.push(byte);
        framed.extend(blob);
        framed
    }
}

fn already_bound_if(opens: bool) -> Decision {
    if opens {
        Decision::AlreadyBound
    } else {
        Decision::DoesNotOpen
    }
}

/// A bare envelope: unbound if it opens with no associated data, bound if it
/// opens as this row. Unbound is tried first, as `binding::open` does.
fn envelope_value(
    key: &[u8; 32],
    bind: Bind,
    row: &Stored,
    blob: &[u8],
) -> Result<Decision, OxyError> {
    let at = bind.binding(row.scope, row.label.as_deref());
    if let Ok(plaintext) = envelope::open_with_key(key, blob) {
        let value = envelope::seal_bound_with_key(key, &plaintext, at.associated_data())?;
        return Ok(Decision::Reseal(Resealed {
            value,
            version: None,
        }));
    }
    Ok(already_bound_if(
        envelope::open_bound_with_key(key, blob, at.associated_data()).is_ok(),
    ))
}

fn workspace_secret(key: &[u8; 32], row: &Stored) -> Result<Decision, OxyError> {
    let Ok(text) = std::str::from_utf8(&row.value) else {
        return Ok(Decision::DoesNotOpen);
    };
    let name = row.label.as_deref().unwrap_or_default();
    let Ok(plaintext) = binding::open_workspace_secret(key, row.scope, name, text) else {
        return Ok(Decision::DoesNotOpen);
    };
    if text.starts_with(WORKSPACE_BOUND_PREFIX) {
        return Ok(Decision::AlreadyBound);
    }
    let value = binding::seal_workspace_secret_as(true, key, row.scope, name, &plaintext)?;
    Ok(Decision::Reseal(Resealed {
        value: value.into_bytes(),
        version: None,
    }))
}

fn org_secret(key: &[u8; 32], row: &Stored) -> Result<Decision, OxyError> {
    let name = row.label.as_deref().unwrap_or_default();
    let Some(version) = row.version else {
        return Ok(Decision::DoesNotOpen);
    };
    let Ok(plaintext) = binding::open_org_secret(key, version, row.scope, name, &row.value) else {
        return Ok(Decision::DoesNotOpen);
    };
    match version {
        ORG_UNBOUND_VERSION => {
            let (value, version) =
                binding::seal_org_secret_as(true, key, row.scope, name, &plaintext)?;
            Ok(Decision::Reseal(Resealed {
                value,
                version: Some(version),
            }))
        }
        ORG_BOUND_VERSION => Ok(Decision::AlreadyBound),
        _ => Ok(Decision::DoesNotOpen),
    }
}
