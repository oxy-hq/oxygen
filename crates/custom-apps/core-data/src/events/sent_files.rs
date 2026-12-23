//! The stored body of a `ctx.apps.send` that carries files: the sent body
//! beside the list of copies the host made in the target's storage, and the
//! host's MAC over that list.
//!
//! The relay never reads a body, and the row's own MAC (`provenance`) covers a
//! body by its size alone, so the list is signed here, with the event it goes
//! with: the id (which is made from the org, the environment, the type and the
//! key), the environment and the type (which names the sender, the target and
//! the calling function). A delivery opens it with [`open`] and still asks that
//! each key is under the verified sender's prefix, whatever the MAC says.

use oxy_shared::custom_apps_planes::storage::handoff::HandedFile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::provenance;

/// The event a list of files goes with.
#[derive(Debug, Clone, Copy)]
pub struct SentWith<'a> {
    pub org_id: Uuid,
    pub event_id: Uuid,
    pub environment: &'a str,
    /// `<sender slug>/call-files:<app>:<function>:<caller function>`.
    pub event_type: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sealed {
    body: Value,
    files: Vec<HandedFile>,
    files_mac: String,
}

/// The stored body for `body` sent with `files`.
pub fn seal(master: &[u8; 32], with: &SentWith<'_>, body: Value, files: Vec<HandedFile>) -> Value {
    let files_mac = hex::encode(provenance::sign_files(master, with, &files));
    // Strings and numbers only: it always serialises.
    serde_json::to_value(Sealed {
        body,
        files,
        files_mac,
    })
    .unwrap_or(Value::Null)
}

/// The sent body and the files the host signed with it. `Err` says why the
/// stored body is not one the host wrote for this event, without its contents.
pub fn open(
    master: &[u8; 32],
    with: &SentWith<'_>,
    stored: Value,
) -> Result<(Value, Vec<HandedFile>), &'static str> {
    let sealed: Sealed = serde_json::from_value(stored)
        .map_err(|_| "the event's body does not hold a list of files")?;
    let mac = hex::decode(&sealed.files_mac).unwrap_or_default();
    if sealed.files.is_empty() || !provenance::verify_files(master, with, &sealed.files, &mac) {
        return Err("the list of files is not the one the platform wrote for this send");
    }
    Ok((sealed.body, sealed.files))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MASTER: [u8; 32] = [7; 32];

    fn with(event: u128) -> SentWith<'static> {
        SentWith {
            org_id: Uuid::from_u128(1),
            event_id: Uuid::from_u128(event),
            environment: "production",
            event_type: "inbox/call-files:receipts:take:go",
        }
    }

    fn file(key: &str) -> HandedFile {
        HandedFile {
            key: key.into(),
            name: "a.pdf".into(),
            content_type: "application/pdf".into(),
            size: 3,
        }
    }

    #[test]
    fn what_was_sealed_opens_for_its_own_event_only() {
        let sealed = seal(&MASTER, &with(2), json!({ "n": 1 }), vec![file("k")]);
        assert_eq!(
            open(&MASTER, &with(2), sealed.clone()),
            Ok((json!({ "n": 1 }), vec![file("k")]))
        );
        for other in [
            with(3),
            SentWith {
                org_id: Uuid::from_u128(9),
                ..with(2)
            },
            SentWith {
                environment: "staging",
                ..with(2)
            },
            SentWith {
                event_type: "other/call-files:receipts:take:go",
                ..with(2)
            },
        ] {
            assert!(open(&MASTER, &other, sealed.clone()).is_err(), "{other:?}");
        }
        assert!(open(&[8; 32], &with(2), sealed).is_err(), "another key");
    }

    /// Every field of every file is signed, and their order.
    #[test]
    fn a_changed_list_does_not_open() {
        let sealed = seal(&MASTER, &with(2), json!(null), vec![file("k"), file("l")]);
        for (pointer, value) in [
            ("/files/0/key", json!("other")),
            ("/files/0/name", json!("b.pdf")),
            ("/files/0/contentType", json!("text/html")),
            ("/files/0/size", json!(4)),
            ("/files", json!([file("l"), file("k")])),
            ("/files", json!([file("k")])),
            ("/files", json!([])),
            ("/filesMac", json!("")),
            ("/filesMac", json!("zz")),
        ] {
            let mut changed = sealed.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(open(&MASTER, &with(2), changed).is_err(), "{pointer}");
        }
        assert!(open(&MASTER, &with(2), json!({ "n": 1 })).is_err());
        assert!(open(&MASTER, &with(2), Value::Null).is_err());
    }
}
