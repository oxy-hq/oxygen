//! `{ files }` on `ctx.apps.call` and `ctx.apps.send`: files of this app's
//! storage, copied into the other app's before its function is told of them
//! (`ctx.caller.files`). Here: what the caller may name, and how a send carries
//! the list. Whether the target may be handed files, the limits and the copies
//! are the run's `AppCalls` (`custom_apps_functions::handoff`), after every
//! check a call or send without files has.
//!
//! Naming a file asks for what reading it asks for: the `storage.read`
//! capability, refused in `ctx.storage.get`'s own words, and the silo that op
//! reads (an environment's, production's same key behind it).
//!
//! **An empty list is no list**: the call or send is the one it was before
//! files existed, to the byte.

use oxy_custom_apps_data::events::sent_files::{SentWith, seal};
use oxy_custom_apps_data::events::{MAX_PAYLOAD_BYTES, jsonb_text_len};
use oxy_custom_apps_runtime::app_calls::NamedFiles;
use oxy_custom_apps_runtime::env_policy::HostOp;
use oxy_custom_apps_runtime::host_error::HostError;
use oxy_shared::custom_apps_planes::storage::handoff::{
    HandedFile, Handoff, MAX_CONTENT_TYPE_CHARS, MAX_HANDED_FILES, longest_shown_name,
};
use serde_json::Value;
use uuid::Uuid;

use super::ProjectFunctionHost;

/// `files` that is not a list of storage keys.
const FILES_INVALID: &str = "AppCallRefused: `files` must be a list of storage keys";

impl ProjectFunctionHost {
    /// The files `payload` names, `None` when it names none.
    pub(super) fn files_of(&self, payload: &Value) -> Result<Option<NamedFiles>, HostError> {
        let Some(keys) = keys_of(payload.get("files")).map_err(HostError::backend)? else {
            return Ok(None);
        };
        self.caps.refuse(HostOp::StorageGet)?;
        let source = self.storage_silo(HostOp::StorageGet)?;
        Ok(Some(NamedFiles { source, keys }))
    }
}

/// The keys under `files`: `None` for an absent, null or empty list.
fn keys_of(files: Option<&Value>) -> Result<Option<Vec<String>>, String> {
    let list = match files {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(list)) if list.is_empty() => return Ok(None),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(FILES_INVALID.to_string()),
    };
    if list.len() > MAX_HANDED_FILES {
        return Err(format!(
            "AppCallRefused: {} files; at most {MAX_HANDED_FILES} files go with one call",
            list.len()
        ));
    }
    let key = |item: &Value| {
        item.as_str()
            .filter(|k| !k.trim().is_empty() && !k.contains('\0'))
            .map(str::to_string)
            .ok_or_else(|| FILES_INVALID.to_string())
    };
    list.iter().map(key).collect::<Result<_, _>>().map(Some)
}

/// Whether `body` fits an event with the list of these files beside it, asked
/// before anything is copied: the list is measured at its longest, since a
/// file's name, type and size are not read yet.
pub(super) fn fits_with_files(
    body: &Value,
    with: &SentWith<'_>,
    keys: &[String],
) -> Result<(), String> {
    // Any ids do: every id is as long.
    let environment = oxy_shared::custom_app_environment::AppEnvironment::parse(with.environment)
        .unwrap_or(oxy_shared::custom_app_environment::AppEnvironment::Production);
    let sender = with.event_type.split('/').next().unwrap_or_default();
    let to = Handoff::new(Uuid::nil(), &environment, sender, with.event_id);
    let listed = (1..).zip(keys).map(|(n, key)| HandedFile {
        key: to.key(n, key),
        name: longest_shown_name(),
        content_type: "x".repeat(MAX_CONTENT_TYPE_CHARS),
        size: u64::MAX,
    });
    let sealed = seal(&[0; 32], with, body.clone(), listed.collect());
    let bytes = jsonb_text_len(&sealed);
    if bytes > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "AppCallRefused: a send's body and the list of its files are held to an event's: \
             {MAX_PAYLOAD_BYTES} bytes of JSON (this one may take {bytes} bytes)"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use oxy_shared::custom_apps_planes::storage::handoff::shown_name;
    use serde_json::json;

    use super::*;

    #[test]
    fn no_files_an_empty_list_and_null_are_one_thing() {
        for none in [None, Some(json!(null)), Some(json!([]))] {
            assert_eq!(keys_of(none.as_ref()), Ok(None));
        }
        assert_eq!(
            keys_of(Some(&json!(["a", "b"]))),
            Ok(Some(vec!["a".into(), "b".into()]))
        );
    }

    #[test]
    fn anything_but_a_short_list_of_keys_is_refused() {
        for bad in [
            json!("a"),
            json!({ "0": "a" }),
            json!([1]),
            json!(["a", null]),
            json!([""]),
            json!(["  "]),
            json!(["a\0b"]),
            json!([["a"]]),
        ] {
            assert_eq!(keys_of(Some(&bad)), Err(FILES_INVALID.to_string()), "{bad}");
        }
        assert!(keys_of(Some(&json!(vec!["a"; 20]))).is_ok());
        let text = keys_of(Some(&json!(vec!["a"; 21]))).unwrap_err();
        assert!(text.contains("21 files; at most 20 files"), "{text}");
    }

    /// What is measured before the copies is never less than what is written.
    #[test]
    fn the_measured_list_is_the_longest_it_can_be() {
        let with = SentWith {
            org_id: Uuid::nil(),
            event_id: Uuid::from_u128(3),
            environment: "staging",
            event_type: "inbox/call-files:receipts:take:go",
        };
        let keys = vec![format!("mail/{}.pdf", "é".repeat(300)); MAX_HANDED_FILES];
        let body = |bytes: usize| json!("x".repeat(bytes));
        assert_eq!(fits_with_files(&body(10), &with, &keys), Ok(()));
        let text = fits_with_files(&body(MAX_PAYLOAD_BYTES - 1000), &with, &keys).unwrap_err();
        assert!(text.contains("list of its files"), "{text}");
        // The largest body that is let through still fits as written.
        let largest = (0..MAX_PAYLOAD_BYTES)
            .rev()
            .step_by(64)
            .find(|n| fits_with_files(&body(*n), &with, &keys).is_ok())
            .expect("some body fits");
        let to = Handoff::new(
            Uuid::from_u128(1),
            &oxy_shared::custom_app_environment::AppEnvironment::Staging,
            "inbox",
            with.event_id,
        );
        let files = (1..)
            .zip(&keys)
            .map(|(n, key)| HandedFile {
                key: to.key(n, key),
                // The longest a kept name is shown as, whatever the key says.
                name: shown_name(&"\u{1F4C4}".repeat(500)),
                content_type: "application/pdf".into(),
                size: 6_000_000,
            })
            .collect();
        let written = seal(&[1; 32], &with, body(largest), files);
        assert!(jsonb_text_len(&written) <= MAX_PAYLOAD_BYTES);
    }
}
