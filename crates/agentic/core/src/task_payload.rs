//! [`TaskPayload`]: a task kind's payload as a type its own crate owns (domain
//! AC0a part 2, `internal-docs/task-spec-registry.md` steps 2-3).
//!
//! A queued task is stored as one JSON object, its `type` tag beside its
//! fields (`agentic_task_queue.spec`, `task_metadata.original_spec`). That
//! shape is a contract with every build that may claim the row, older ones
//! included, so it cannot change. What changes is who names the fields: the
//! crate that runs a kind declares a payload struct with the same keys and the
//! same serde attributes as the stored form, and reads and writes its tasks
//! through it. Nothing outside this crate then has to spell the kind's
//! [`TaskSpec`] variant.
//!
//! The variants stay, as deserialization shims. Both directions of the door go
//! *through* them, so a payload's stored bytes are exactly the shim's own
//! serialization, which is what a build that predates the payload type wrote
//! and reads:
//!
//! - [`TaskSpec::from_payload`] serializes the payload, puts the kind's tag in
//!   front, and parses the result as a [`TaskSpec`]. A payload that does not
//!   fit its kind's stored form is refused here, at enqueue, not at claim.
//! - [`TaskSpec::decode`] refuses a task of another kind, then reads the
//!   stored fields into the payload. A stored form that does not fit the
//!   payload is an error the executor fails the task with; it never falls
//!   back to a default.
//!
//! The shims, and the `source_type` / `chain_label` mappings beside them in
//! [`crate::task_kind`], go when a release has passed in which no build can
//! still write a row the payload types do not read (step 4).

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::delegation::TaskSpec;
use crate::task_kind::TaskKind;

/// The key a stored task carries its kind under.
const TYPE_TAG: &str = "type";

/// A task kind's own payload: the stored fields of its tasks, with the same
/// keys and serde attributes as the kind's stored form.
///
/// Implemented by the crate that runs the kind, never here. The wire fixtures
/// of an implementation should pin each stored form both ways (payload to
/// stored JSON, stored JSON to payload); `oxy-compile-runtime`'s `task` module
/// is the first.
pub trait TaskPayload: Serialize + DeserializeOwned {
    /// The kind this payload's tasks are stored and dispatched under.
    const KIND: TaskKind;
}

/// Why a payload and a stored task did not meet.
#[derive(Debug, thiserror::Error)]
pub enum PayloadError {
    /// A task of one kind read as another kind's payload.
    #[error("a `{found}` task cannot be read as a `{expected}` payload")]
    WrongKind { expected: TaskKind, found: TaskKind },
    /// A payload that is not a JSON object has no fields to store.
    #[error("a `{0}` payload must serialize to a JSON object")]
    NotAnObject(TaskKind),
    /// The `type` key is the kind's tag; a payload may not name it.
    #[error("a `{0}` payload names a `type` field, which is the kind's tag")]
    TagTaken(TaskKind),
    /// The payload does not serialize, or is not its kind's stored form.
    #[error("a `{kind}` payload is not a stored `{kind}` task: {source}")]
    Encode {
        kind: TaskKind,
        #[source]
        source: serde_json::Error,
    },
    /// The stored task does not read as its kind's payload.
    #[error("a stored `{kind}` task does not decode as its payload: {source}")]
    Decode {
        kind: TaskKind,
        #[source]
        source: serde_json::Error,
    },
}

impl TaskSpec {
    /// The stored task for `payload`: its kind's tag, then its fields, parsed
    /// as the kind's shim variant.
    ///
    /// Refuses a payload whose fields are not its kind's stored form, and one
    /// whose kind this build has no variant for, so a row that would not parse
    /// at claim is never written.
    pub fn from_payload<P: TaskPayload>(payload: &P) -> Result<TaskSpec, PayloadError> {
        let kind = P::KIND;
        let fields = match serde_json::to_value(payload) {
            Ok(Value::Object(fields)) => fields,
            Ok(_) => return Err(PayloadError::NotAnObject(kind)),
            Err(source) => return Err(PayloadError::Encode { kind, source }),
        };
        if fields.contains_key(TYPE_TAG) {
            return Err(PayloadError::TagTaken(kind));
        }
        let mut stored = Map::with_capacity(fields.len() + 1);
        stored.insert(TYPE_TAG.to_string(), Value::String(kind.to_string()));
        stored.extend(fields);
        let spec: TaskSpec = serde_json::from_value(Value::Object(stored)).map_err(|source| {
            PayloadError::Encode {
                kind: kind.clone(),
                source,
            }
        })?;
        // The tag decides the variant, so this holds by construction; checked
        // so a shim whose tag drifted from its kind fails here, not at claim.
        if spec.kind() != kind {
            return Err(PayloadError::WrongKind {
                expected: kind,
                found: spec.kind(),
            });
        }
        Ok(spec)
    }

    /// This task's payload as `P`, if it is a `P::KIND` task.
    ///
    /// A task of another kind is refused before anything is read, and a
    /// stored form `P` does not accept is an error, never a default.
    pub fn decode<P: TaskPayload>(&self) -> Result<P, PayloadError> {
        let found = self.kind();
        if found != P::KIND {
            return Err(PayloadError::WrongKind {
                expected: P::KIND,
                found,
            });
        }
        let mut fields = match serde_json::to_value(self) {
            Ok(Value::Object(fields)) => fields,
            Ok(_) => return Err(PayloadError::NotAnObject(found)),
            Err(source) => {
                return Err(PayloadError::Decode {
                    kind: found,
                    source,
                });
            }
        };
        fields.remove(TYPE_TAG);
        serde_json::from_value(Value::Object(fields)).map_err(|source| PayloadError::Decode {
            kind: found,
            source,
        })
    }
}

#[cfg(test)]
#[path = "task_payload_tests.rs"]
mod tests;
