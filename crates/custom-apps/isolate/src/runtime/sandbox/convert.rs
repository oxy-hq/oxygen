//! The explicit conversions between the domain types and the wire's own
//! (`super::wire`): `HostCall` and `WireCall`, a host op's reply and
//! `WireReply`, `HostError`, `RuntimeError` and a run's result. Field by field,
//! with no `Serialize` on a domain type, so the protocol changes only here.

use serde::{Deserialize, Serialize};

use super::super::host_call::HostCall;
use super::super::ops::HostReply;
use super::wire::{
    Done, WireCall, WireError, WireHostError, WireHostErrorKind, WireOutcome, WireReply,
    WireRuntimeError, malformed,
};
use oxy_custom_apps_runtime::env_policy::Family;
use oxy_custom_apps_runtime::function_ctx::{FnResponse, ReadFlags, RuntimeError};
use oxy_custom_apps_runtime::host_error::{CapabilityArea, HostError, HostErrorKind};

// --- `HostCall` ----------------------------------------------------------

/// Each family's name on this wire. Its own table, not `Family::wire`: the
/// protocol changes only when this does.
pub(super) const FAMILIES: [(Family, &str); 21] = [
    (Family::Query, "query"),
    (Family::QueryStream, "query_stream"),
    (Family::Fetch, "fetch"),
    (Family::Semantic, "semantic"),
    (Family::Airway, "airway"),
    (Family::Warehouse, "warehouse"),
    (Family::Tx, "tx"),
    (Family::Oltp, "oltp"),
    (Family::Airhouse, "airhouse"),
    (Family::Storage, "storage"),
    (Family::Secrets, "secrets"),
    (Family::Email, "email"),
    (Family::Notify, "notify"),
    (Family::Org, "org"),
    (Family::Platform, "platform"),
    (Family::Math, "math"),
    (Family::Events, "events"),
    (Family::Apps, "apps"),
    (Family::Oxygen, "oxygen"),
    (Family::Llm, "llm"),
    (Family::Tasks, "tasks"),
];

pub(super) fn family_name(family: Family) -> &'static str {
    FAMILIES
        .iter()
        .find(|(f, _)| *f == family)
        .map_or("", |(_, name)| name)
}

pub(super) fn family_of(name: &str) -> Option<Family> {
    FAMILIES.iter().find(|(_, n)| *n == name).map(|(f, _)| *f)
}

/// `ctx.fetch`'s arguments.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchArgs {
    url: String,
    init: serde_json::Value,
}

/// `ctx.airway.run`'s arguments.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AirwayArgs {
    pipeline: String,
    variables: serde_json::Value,
}

/// `ctx.secrets.set`'s arguments.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretArgs {
    key: String,
    value: String,
}

fn to_value<T: Serialize>(args: T) -> serde_json::Value {
    serde_json::to_value(args).unwrap_or_default()
}

fn from_value<T: serde::de::DeserializeOwned>(payload: serde_json::Value) -> Result<T, WireError> {
    serde_json::from_value(payload).map_err(malformed)
}

/// An op's named arguments, from an object only: serde would also take them
/// positionally, from an array, which no isolate sends.
fn args<T: serde::de::DeserializeOwned>(payload: serde_json::Value) -> Result<T, WireError> {
    match payload.is_object() {
        true => from_value(payload),
        false => Err(malformed("arguments that are not an object")),
    }
}

impl WireCall {
    /// The call the isolate sent, as a frame describes it, and the channel its
    /// answer goes back on, which stays with the child.
    pub(super) fn from_host_call(call: HostCall) -> (WireCall, HostReply) {
        let family = family_name(call.family()).to_string();
        let op = call.sub_op().map(str::to_string);
        let (payload, reply) = match call {
            HostCall::Query { sql, reply } | HostCall::QueryStream { sql, reply } => {
                (serde_json::Value::String(sql), reply)
            }
            HostCall::Fetch { url, init, reply } => (to_value(FetchArgs { url, init }), reply),
            HostCall::AirwayRun {
                pipeline_ref,
                variables,
                reply,
            } => (
                to_value(AirwayArgs {
                    pipeline: pipeline_ref,
                    variables,
                }),
                reply,
            ),
            HostCall::SecretsSet { key, value, reply } => {
                (to_value(SecretArgs { key, value }), reply)
            }
            HostCall::SemanticQuery { spec: value, reply }
            | HostCall::SendEmail {
                input: value,
                reply,
            }
            | HostCall::Notify {
                input: value,
                reply,
            }
            | HostCall::PlatformFacts { opts: value, reply }
            | HostCall::LlmComplete {
                request: value,
                reply,
            }
            | HostCall::TasksEnqueue {
                payload: value,
                reply,
            } => (value, reply),
            HostCall::OrgPeople { reply }
            | HostCall::OrgPlaces { reply }
            | HostCall::OrgAssignments { reply } => (serde_json::Value::Null, reply),
            HostCall::WarehouseWrite { payload, reply, .. }
            | HostCall::Storage { payload, reply, .. }
            | HostCall::Tx { payload, reply, .. }
            | HostCall::Oltp { payload, reply, .. }
            | HostCall::Airhouse { payload, reply, .. }
            | HostCall::Math { payload, reply, .. }
            | HostCall::Events { payload, reply, .. }
            | HostCall::Apps { payload, reply, .. }
            | HostCall::TasksHold { payload, reply, .. }
            | HostCall::AppAction { payload, reply, .. } => (payload, reply),
        };
        let call = WireCall {
            family,
            op,
            payload,
        };
        (call, reply)
    }

    /// The call this frame describes, answering on `reply`. `Malformed` for a
    /// family off the table, a sub-op its family cannot take, or arguments of
    /// the wrong shape. A sub-op its family takes but the registry does not
    /// list passes: the broker refuses it as unknown, as it does today.
    pub(super) fn into_host_call(self, reply: HostReply) -> Result<HostCall, WireError> {
        let family = family_of(&self.family)
            .ok_or_else(|| malformed(format!("unknown family '{}'", self.family)))?;
        let WireCall { op, payload, .. } = self;
        let call = match (op, takes_named_sub_op(family)) {
            (Some(op), true) => with_sub_op(family, op, payload, reply)?,
            (op, false) => fixed_call(family, op.as_deref(), payload, reply)?,
            (None, true) => return Err(malformed("a family with sub-ops named none")),
        };
        Ok(call)
    }
}

/// Families whose sub-op is the isolate's string.
fn takes_named_sub_op(family: Family) -> bool {
    matches!(
        family,
        Family::Warehouse
            | Family::Storage
            | Family::Tx
            | Family::Oltp
            | Family::Airhouse
            | Family::Math
            | Family::Events
            | Family::Apps
            | Family::Oxygen
    )
}

fn with_sub_op(
    family: Family,
    op: String,
    payload: serde_json::Value,
    reply: HostReply,
) -> Result<HostCall, WireError> {
    Ok(match family {
        Family::Warehouse => HostCall::WarehouseWrite { op, payload, reply },
        Family::Storage => HostCall::Storage { op, payload, reply },
        Family::Tx => HostCall::Tx { op, payload, reply },
        Family::Oltp => HostCall::Oltp { op, payload, reply },
        Family::Airhouse => HostCall::Airhouse { op, payload, reply },
        Family::Math => HostCall::Math { op, payload, reply },
        Family::Events => HostCall::Events { op, payload, reply },
        Family::Apps => HostCall::Apps { op, payload, reply },
        Family::Oxygen => HostCall::AppAction { op, payload, reply },
        _ => return Err(malformed("not a family with sub-ops")),
    })
}

/// A family whose sub-op is fixed (or absent). The frame's `op` must be the
/// one the built call reports, so a frame cannot name a sub-op the isolate
/// could not have sent.
fn fixed_call(
    family: Family,
    op: Option<&str>,
    payload: serde_json::Value,
    reply: HostReply,
) -> Result<HostCall, WireError> {
    let call = match family {
        Family::Query => HostCall::Query {
            sql: from_value(payload)?,
            reply,
        },
        Family::QueryStream => HostCall::QueryStream {
            sql: from_value(payload)?,
            reply,
        },
        Family::Fetch => {
            let FetchArgs { url, init } = args(payload)?;
            HostCall::Fetch { url, init, reply }
        }
        Family::Airway => {
            let AirwayArgs {
                pipeline,
                variables,
            } = args(payload)?;
            HostCall::AirwayRun {
                pipeline_ref: pipeline,
                variables,
                reply,
            }
        }
        Family::Secrets => {
            let SecretArgs { key, value } = args(payload)?;
            HostCall::SecretsSet { key, value, reply }
        }
        Family::Org => org_call(op, payload, reply)?,
        Family::Tasks => tasks_call(op, payload, reply)?,
        _ => value_call(family, payload, reply)?,
    };
    match call.sub_op() == op {
        true => Ok(call),
        false => Err(malformed(format!(
            "family '{}' takes no sub-op '{}'",
            family_name(family),
            op.unwrap_or_default()
        ))),
    }
}

/// `ctx.org.*`: no arguments, the sub-op picks the call.
fn org_call(
    op: Option<&str>,
    payload: serde_json::Value,
    reply: HostReply,
) -> Result<HostCall, WireError> {
    if !payload.is_null() {
        return Err(malformed("ctx.org takes no arguments"));
    }
    match op {
        Some("people") => Ok(HostCall::OrgPeople { reply }),
        Some("places") => Ok(HostCall::OrgPlaces { reply }),
        Some("assignments") => Ok(HostCall::OrgAssignments { reply }),
        _ => Err(malformed("unknown ctx.org sub-op")),
    }
}

/// `ctx.tasks.*`: `enqueue` is the one-value call it always was on this
/// wire; `hold`, `release` and `held` carry their sub-op.
fn tasks_call(
    op: Option<&str>,
    payload: serde_json::Value,
    reply: HostReply,
) -> Result<HostCall, WireError> {
    match op {
        Some(op @ ("hold" | "release" | "held")) => Ok(HostCall::TasksHold {
            op: op.to_string(),
            payload,
            reply,
        }),
        _ => value_call(Family::Tasks, payload, reply),
    }
}

/// A family whose one argument is a JSON value.
fn value_call(
    family: Family,
    value: serde_json::Value,
    reply: HostReply,
) -> Result<HostCall, WireError> {
    Ok(match family {
        Family::Semantic => HostCall::SemanticQuery { spec: value, reply },
        Family::Email => HostCall::SendEmail {
            input: value,
            reply,
        },
        Family::Notify => HostCall::Notify {
            input: value,
            reply,
        },
        Family::Platform => HostCall::PlatformFacts { opts: value, reply },
        Family::Llm => HostCall::LlmComplete {
            request: value,
            reply,
        },
        Family::Tasks => HostCall::TasksEnqueue {
            payload: value,
            reply,
        },
        _ => return Err(malformed("not a single-value family")),
    })
}

// --- replies and errors --------------------------------------------------

/// Each capability area's name on this wire.
pub(super) const AREAS: [(CapabilityArea, &str); 13] = [
    (CapabilityArea::Secrets, "secrets"),
    (CapabilityArea::Email, "email"),
    (CapabilityArea::Notify, "notify"),
    (CapabilityArea::Org, "org"),
    (CapabilityArea::Platform, "platform"),
    (CapabilityArea::Storage, "storage"),
    (CapabilityArea::Oltp, "oltp"),
    (CapabilityArea::Airhouse, "airhouse"),
    (CapabilityArea::Decisions, "decisions"),
    (CapabilityArea::Events, "events"),
    (CapabilityArea::Apps, "apps"),
    (CapabilityArea::Oxygen, "oxygen"),
    (CapabilityArea::Llm, "llm"),
];

impl WireReply {
    /// A broker's answer; `None` when it dropped the call unanswered.
    pub(super) fn of(result: Option<Result<serde_json::Value, HostError>>) -> Self {
        match result {
            Some(Ok(value)) => WireReply::Value(value),
            Some(Err(error)) => WireReply::Error(WireHostError::of(&error)),
            None => WireReply::Dropped,
        }
    }

    /// What the isolate's reply channel gets; `None` to drop it.
    pub(super) fn into_result(
        self,
    ) -> Result<Option<Result<serde_json::Value, HostError>>, WireError> {
        Ok(match self {
            WireReply::Value(value) => Some(Ok(value)),
            WireReply::Error(error) => Some(Err(error.into_host_error()?)),
            WireReply::Dropped => None,
        })
    }
}

impl WireHostError {
    pub(super) fn of(error: &HostError) -> Self {
        let kind = match error.kind {
            HostErrorKind::CapabilityMissing { area } => {
                let name = AREAS
                    .iter()
                    .find(|(a, _)| *a == area)
                    .map_or("", |(_, n)| n);
                WireHostErrorKind::CapabilityMissing(name.to_string())
            }
            HostErrorKind::Held => WireHostErrorKind::Held,
            HostErrorKind::Refused => WireHostErrorKind::Refused,
            HostErrorKind::Backend => WireHostErrorKind::Backend,
            HostErrorKind::Threw => WireHostErrorKind::Threw,
            HostErrorKind::Internal => WireHostErrorKind::Internal,
            HostErrorKind::MemoryLimit => WireHostErrorKind::MemoryLimit,
            // A run's end, never a host call's reply: nothing a parent sends
            // a child carries one.
            HostErrorKind::SandboxCrashed | HostErrorKind::SandboxProtocol => {
                WireHostErrorKind::Internal
            }
        };
        WireHostError {
            kind,
            message: error.message.clone(),
        }
    }

    pub(super) fn into_host_error(self) -> Result<HostError, WireError> {
        let kind = match self.kind {
            WireHostErrorKind::CapabilityMissing(name) => HostErrorKind::CapabilityMissing {
                area: AREAS
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(a, _)| *a)
                    .ok_or_else(|| malformed(format!("unknown capability area '{name}'")))?,
            },
            WireHostErrorKind::Held => HostErrorKind::Held,
            WireHostErrorKind::Refused => HostErrorKind::Refused,
            WireHostErrorKind::Backend => HostErrorKind::Backend,
            WireHostErrorKind::Threw => HostErrorKind::Threw,
            WireHostErrorKind::Internal => HostErrorKind::Internal,
            WireHostErrorKind::MemoryLimit => HostErrorKind::MemoryLimit,
        };
        Ok(HostError {
            kind,
            message: self.message,
        })
    }
}

impl WireRuntimeError {
    pub(super) fn of(error: &RuntimeError) -> Self {
        match error {
            RuntimeError::Js(message) => WireRuntimeError::Js(message.clone()),
            RuntimeError::Cancelled => WireRuntimeError::Cancelled,
            RuntimeError::Timeout => WireRuntimeError::Timeout,
            RuntimeError::OutOfMemory => WireRuntimeError::OutOfMemory,
            RuntimeError::CpuLimit { limit_ms } => WireRuntimeError::CpuLimit(*limit_ms),
            RuntimeError::Overloaded => WireRuntimeError::Overloaded,
            RuntimeError::Internal(message) => WireRuntimeError::Internal(message.clone()),
            // Only a parent decides these, about a child; a child never has
            // one to report, so the wire has no frame for them.
            error @ (RuntimeError::SandboxCrashed(_) | RuntimeError::SandboxProtocol(_)) => {
                WireRuntimeError::Internal(error.to_string())
            }
        }
    }

    pub(super) fn into_runtime_error(self) -> RuntimeError {
        match self {
            WireRuntimeError::Js(message) => RuntimeError::Js(message),
            WireRuntimeError::Cancelled => RuntimeError::Cancelled,
            WireRuntimeError::Timeout => RuntimeError::Timeout,
            WireRuntimeError::OutOfMemory => RuntimeError::OutOfMemory,
            WireRuntimeError::CpuLimit(limit_ms) => RuntimeError::CpuLimit { limit_ms },
            WireRuntimeError::Overloaded => RuntimeError::Overloaded,
            WireRuntimeError::Internal(message) => RuntimeError::Internal(message),
        }
    }

    /// Whether only the parent can have decided this: admission, its timers,
    /// its cancel. A child that reports one is lying about its own run.
    pub(super) fn is_the_parents(&self) -> bool {
        matches!(
            self,
            WireRuntimeError::Cancelled
                | WireRuntimeError::Timeout
                | WireRuntimeError::CpuLimit(_)
                | WireRuntimeError::Overloaded
        )
    }
}

impl Done {
    pub(super) fn of(result: Result<FnResponse, RuntimeError>, init_ms: Option<u32>) -> Self {
        let outcome = match result {
            Ok(response) => WireOutcome::Response {
                status: response.status,
                body: response.body,
                read_clock: response.read_flags.clock,
                read_random: response.read_flags.random,
            },
            Err(error) => WireOutcome::Error(WireRuntimeError::of(&error)),
        };
        Done { outcome, init_ms }
    }

    pub(super) fn into_result(self) -> Result<FnResponse, RuntimeError> {
        match self.outcome {
            WireOutcome::Response {
                status,
                body,
                read_clock,
                read_random,
            } => Ok(FnResponse {
                status,
                body,
                read_flags: ReadFlags {
                    clock: read_clock,
                    random: read_random,
                },
            }),
            WireOutcome::Error(error) => Err(error.into_runtime_error()),
        }
    }
}
