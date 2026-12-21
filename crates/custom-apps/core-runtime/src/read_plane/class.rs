//! What each host op is to the read plane: a read it can track, a read it
//! cannot, or a side effect a read-only function may not make.
//!
//! One exhaustive `match` over [`HostOp`] with no `_` arm, like the
//! environment policy beside it, so a new op does not compile until someone
//! decides what it is here.

use oxy_shared::read_plane::Uncacheable;

use crate::env_policy::HostOp;

/// What a host op is to a read-only function and its cached result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadClass {
    /// A read whose relations the plane records: the result may be cached
    /// until one of them is written.
    Read,
    /// A read the plane does not track but which changes slowly: the result
    /// may be cached for at most this many seconds.
    Bounded(u32),
    /// A read that makes the result uncacheable, for this reason.
    Uncacheable(Uncacheable),
    /// A write or a send: refused in a read-only function
    /// (`ReadOnlyFunction`).
    SideEffect,
}

/// How long a result that read the org's directory (`ctx.org.*`) may be
/// kept. Membership changes are not invalidations.
pub const ORG_READ_TTL_SECS: u32 = 60;

/// What `op` is to the read plane.
///
/// `fetch` is [`ReadClass::SideEffect`] here because the op alone does not say
/// its method: [`fetch_read_class`] refines it to a read for `GET` and `HEAD`.
/// A caller that does not ask refuses every fetch, which fails closed.
pub const fn read_class(op: HostOp) -> ReadClass {
    use ReadClass::{Bounded, Read, SideEffect};
    match op {
        // Reads whose SQL the plane parses for the relations it reads.
        HostOp::Query
        | HostOp::QueryStream
        | HostOp::SemanticQuery
        | HostOp::WarehouseQuery
        | HostOp::OltpQuery
        | HostOp::AirhouseQuery => Read,

        HostOp::OrgPeople | HostOp::OrgPlaces | HostOp::OrgAssignments => {
            Bounded(ORG_READ_TTL_SECS)
        }

        HostOp::StorageGetDownloadUrl
        | HostOp::StorageGet
        | HostOp::StorageHead
        | HostOp::StorageList => ReadClass::Uncacheable(Uncacheable::Storage),

        // Reads of state the plane is never told changed.
        HostOp::PlatformFacts
        | HostOp::MathRun
        | HostOp::MathLatestRun
        | HostOp::MathDetail
        | HostOp::MathLiveParameters
        | HostOp::FrontlineDevicesList
        | HostOp::EventsChanges
        // A hold the app or its admins lift at any time, told to no plane.
        | HostOp::TasksHeld => ReadClass::Uncacheable(Uncacheable::UnclassifiedOp),

        // Every transaction op, a read inside one included: a transaction
        // exists to write.
        HostOp::TxBegin
        | HostOp::TxBeginOltp
        | HostOp::TxQuery
        | HostOp::TxExec
        | HostOp::TxCommit
        | HostOp::TxRollback
        | HostOp::TxPublish => SideEffect,

        HostOp::Fetch
        | HostOp::AirwayRun
        | HostOp::WarehouseInsert
        | HostOp::WarehouseExec
        | HostOp::WarehouseUpsert
        | HostOp::OltpExec
        | HostOp::AirhouseExec
        | HostOp::AirhouseAppend
        | HostOp::StorageGetUploadUrl
        | HostOp::StoragePut
        | HostOp::StorageDelete
        | HostOp::StorageCopy
        | HostOp::SecretsSet
        | HostOp::EmailSend
        | HostOp::Notify
        | HostOp::MathSimulate
        | HostOp::MathOptimize
        | HostOp::MathSetLiveParameters
        | HostOp::FrontlineDevicesCreate
        | HostOp::FrontlineDevicesReissueLink
        | HostOp::FrontlineDevicesRevoke
        | HostOp::SourceUploadsReport
        | HostOp::EventsPublish
        | HostOp::AppsCall
        | HostOp::AppsSend
        // Spends the org's key on every call, so a cached result must never
        // replay it or skip it.
        | HostOp::LlmComplete
        // Queues a run of the app's function: a result replayed from a cache
        // would skip it.
        | HostOp::TasksEnqueue
        // Stops or starts the environment's queued runs.
        | HostOp::TasksHold
        | HostOp::TasksRelease => SideEffect,
    }
}

/// What a `ctx.fetch` with this method is: a `GET` or `HEAD` reads something
/// that changes without telling the plane; any other method may write.
pub fn fetch_read_class(method: &str) -> ReadClass {
    if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        ReadClass::Uncacheable(Uncacheable::ExternalFetch)
    } else {
        ReadClass::SideEffect
    }
}

#[cfg(test)]
#[path = "class_tests.rs"]
mod tests;
