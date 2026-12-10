//! `read_class` covers every op in `HostOp::ALL`, and agrees with what the
//! host-op registry already says about each one.

use std::collections::BTreeSet;

use super::*;
use oxy_custom_apps_runtime::env_policy::{Capability, HoldBy, Verb};

/// `read_class` is usable in a constant, as its signature promises.
const _: ReadClass = read_class(HostOp::Query);

fn names_where(pred: impl Fn(ReadClass) -> bool) -> BTreeSet<&'static str> {
    HostOp::ALL
        .iter()
        .filter(|op| pred(read_class(**op)))
        .map(|op| op.spec().name)
        .collect()
}

#[test]
fn the_tracked_reads_are_exactly_the_sql_reads() {
    let expected: BTreeSet<_> = [
        "query",
        "query_stream",
        "semantic.query",
        "warehouse.query",
        "oltp.query",
        "airhouse.query",
    ]
    .into();
    assert_eq!(names_where(|c| c == ReadClass::Read), expected);
}

#[test]
fn org_reads_are_bounded_and_nothing_else_is() {
    let org: BTreeSet<_> = HostOp::NAMES
        .iter()
        .copied()
        .filter(|n| n.starts_with("org."))
        .collect();
    assert_eq!(org.len(), 3);
    assert_eq!(
        names_where(|c| c == ReadClass::Bounded(ORG_READ_TTL_SECS)),
        org
    );
    assert_eq!(names_where(|c| matches!(c, ReadClass::Bounded(_))), org);
}

#[test]
fn every_transaction_and_app_call_op_is_a_side_effect() {
    for op in HostOp::ALL {
        let name = op.spec().name;
        if name.starts_with("tx.") || name.starts_with("apps.") {
            assert_eq!(read_class(*op), ReadClass::SideEffect, "{name}");
        }
    }
}

/// The registry's held-write verbs say which ops change something; the read
/// plane may never call one of those a read, nor a broker read a side effect.
#[test]
fn read_class_agrees_with_the_registry_verbs() {
    for op in HostOp::ALL {
        let spec = op.spec();
        let class = read_class(*op);
        let HoldBy::Broker {
            verb: Verb::Fixed(verb),
            ..
        } = spec.holds
        else {
            continue;
        };
        match verb {
            "QUERY" => assert_eq!(class, ReadClass::Read, "{}", spec.name),
            "READ" => assert_ne!(class, ReadClass::SideEffect, "{}", spec.name),
            _ => assert_eq!(class, ReadClass::SideEffect, "{} ({verb})", spec.name),
        }
    }
}

/// An op behind a capability that writes or sends is a side effect, whatever
/// else it does.
#[test]
fn every_op_behind_a_write_capability_is_a_side_effect() {
    for op in HostOp::ALL {
        let spec = op.spec();
        let writes = matches!(
            spec.capability,
            Capability::WarehouseWrite
                | Capability::StorageWrite
                | Capability::StorageReadAndWrite
                | Capability::SecretsWrite
                | Capability::EmailSend
                | Capability::Notify
                | Capability::Events
                | Capability::Calls
                | Capability::SourceUploads
        );
        if writes {
            assert_eq!(read_class(*op), ReadClass::SideEffect, "{}", spec.name);
        }
    }
}

#[test]
fn storage_reads_are_uncacheable_for_storage() {
    for name in [
        "storage.getDownloadUrl",
        "storage.get",
        "storage.head",
        "storage.list",
    ] {
        let op = HostOp::ALL
            .iter()
            .find(|op| op.spec().name == name)
            .expect(name);
        assert_eq!(
            read_class(*op),
            ReadClass::Uncacheable(Uncacheable::Storage),
            "{name}"
        );
    }
}

/// `fetch` fails closed on its own; its method makes a read of it.
#[test]
fn a_fetch_is_a_read_only_by_its_method() {
    assert_eq!(read_class(HostOp::Fetch), ReadClass::SideEffect);
    for method in ["GET", "HEAD", "get", "Head"] {
        assert_eq!(
            fetch_read_class(method),
            ReadClass::Uncacheable(Uncacheable::ExternalFetch),
            "{method}"
        );
    }
    for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS", ""] {
        assert_eq!(fetch_read_class(method), ReadClass::SideEffect, "{method}");
    }
}
