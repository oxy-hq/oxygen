//! The read plane's wire types round-trip through JSON, and `overlaps` is the
//! relation a cache can match writes by: symmetric, reflexive, a wildcard
//! matches everything in its home, and nothing crosses a plane or a home.

use super::*;
use proptest::collection::{btree_set, vec};
use proptest::option;
use proptest::prelude::*;

/// Names drawn from a small alphabet so generated keys collide often enough
/// for the overlap properties to see equal names, not only distinct ones.
fn name() -> impl Strategy<Value = String> {
    "[a-c]{1,2}"
}

fn plane() -> impl Strategy<Value = Plane> {
    prop::sample::select(Plane::ALL.to_vec())
}

fn relation() -> impl Strategy<Value = RelationKey> {
    (plane(), name(), option::of(name()), option::of(name())).prop_map(
        |(plane, home, schema, table)| RelationKey {
            plane,
            home,
            schema,
            table,
        },
    )
}

fn uncacheable() -> impl Strategy<Value = Uncacheable> {
    prop::sample::select(Uncacheable::ALL.to_vec())
}

fn read_set() -> impl Strategy<Value = ReadSet> {
    (
        btree_set(relation(), 0..6),
        option::of(any::<u32>()),
        option::of(uncacheable()),
    )
        .prop_map(|(relations, ttl_cap_secs, uncacheable)| ReadSet {
            relations,
            ttl_cap_secs,
            uncacheable,
        })
}

fn scope() -> impl Strategy<Value = Scope> {
    prop_oneof![
        vec(relation(), 0..6).prop_map(Scope::Relations),
        Just(Scope::Project),
        (
            any::<i64>(),
            any::<i64>(),
            option::of(vec(relation(), 0..6))
        )
            .prop_map(|(since, newest, changed)| Scope::Lake {
                since,
                newest,
                changed,
            }),
    ]
}

fn invalidation() -> impl Strategy<Value = Invalidation> {
    (any::<u8>(), any::<u128>(), "[a-z_]{0,16}", scope()).prop_map(|(v, id, source, scope)| {
        Invalidation {
            v,
            project_id: Uuid::from_u128(id),
            source,
            scope,
        }
    })
}

proptest! {
    #[test]
    fn a_read_set_round_trips_through_json(set in read_set()) {
        let json = serde_json::to_string(&set).unwrap();
        prop_assert_eq!(serde_json::from_str::<ReadSet>(&json).unwrap(), set);
    }

    #[test]
    fn an_invalidation_round_trips_through_json(i in invalidation()) {
        let json = serde_json::to_string(&i).unwrap();
        prop_assert_eq!(serde_json::from_str::<Invalidation>(&json).unwrap(), i);
    }

    #[test]
    fn a_notify_payload_fits_and_never_narrows(
        i in invalidation(),
        extra in vec(relation(), 0..400),
        long_source in "[a-z]{0,9000}",
    ) {
        let mut wide = i.clone();
        wide.source = long_source;
        if let Scope::Relations(keys) = &mut wide.scope {
            keys.extend(extra);
        }
        for each in [&i, &wide] {
            let payload = each.notify_payload();
            prop_assert!(payload.len() <= MAX_NOTIFY_BYTES, "{} bytes", payload.len());
            let back: Invalidation = serde_json::from_str(&payload).unwrap();
            prop_assert_eq!(back.project_id, each.project_id);
            // Either sent as is, or widened to the whole project.
            prop_assert!(back == *each || back.scope == Scope::Project);
        }
    }

    #[test]
    fn overlaps_is_symmetric_and_reflexive(a in relation(), b in relation()) {
        prop_assert!(a.overlaps(&a));
        prop_assert_eq!(a.overlaps(&b), b.overlaps(&a));
    }

    #[test]
    fn a_wildcard_overlaps_everything_in_its_home(a in relation(), schema in option::of(name())) {
        let whole_home = RelationKey { schema: None, table: None, ..a.clone() };
        prop_assert!(whole_home.overlaps(&a));
        let whole_schema = RelationKey { schema, table: None, ..a.clone() };
        prop_assert_eq!(
            whole_schema.overlaps(&a),
            whole_schema.schema.is_none() || a.schema.is_none() || whole_schema.schema == a.schema
        );
    }

    #[test]
    fn nothing_overlaps_across_a_plane_or_a_home(a in relation(), b in relation()) {
        if a.plane != b.plane || a.home != b.home {
            prop_assert!(!a.overlaps(&b));
        }
    }

    #[test]
    fn two_named_relations_overlap_only_when_equal(
        plane in plane(), home in name(), s1 in name(), t1 in name(), s2 in name(), t2 in name()
    ) {
        let a = RelationKey { plane, home: home.clone(), schema: Some(s1), table: Some(t1) };
        let b = RelationKey { plane, home, schema: Some(s2), table: Some(t2) };
        prop_assert_eq!(a.overlaps(&b), a == b);
    }
}

#[test]
fn new_lowercases_every_name() {
    let key = RelationKey::new(Plane::Oltp, "Production", Some("App_X"), Some("Orders"));
    assert_eq!(
        key,
        RelationKey {
            plane: Plane::Oltp,
            home: "production".into(),
            schema: Some("app_x".into()),
            table: Some("orders".into()),
        }
    );
    assert!(key.overlaps(&RelationKey::new(
        Plane::Oltp,
        "PRODUCTION",
        Some("app_x"),
        None
    )));
}

/// The codes are a wire contract (`x-oxy-fn-cache`, metric labels): each is
/// what serde writes, and no two are equal.
#[test]
fn codes_are_what_serde_writes() {
    for reason in Uncacheable::ALL {
        assert_eq!(
            serde_json::to_value(reason).unwrap(),
            serde_json::json!(reason.code())
        );
    }
    let codes: std::collections::BTreeSet<_> = Uncacheable::ALL.iter().map(|r| r.code()).collect();
    assert_eq!(codes.len(), Uncacheable::ALL.len());
    for plane in Plane::ALL {
        assert_eq!(
            serde_json::to_value(plane).unwrap(),
            serde_json::json!(plane.code())
        );
    }
}

/// The payload shape the fan-out and the SDK-facing stream read, pinned.
#[test]
fn an_invalidation_reads_as_documented() {
    let i = Invalidation {
        v: INVALIDATION_VERSION,
        project_id: Uuid::nil(),
        source: "function".into(),
        scope: Scope::Relations(vec![RelationKey::new(
            Plane::Lake,
            "lake",
            Some("app_x"),
            Some("orders"),
        )]),
    };
    assert_eq!(
        serde_json::to_value(&i).unwrap(),
        serde_json::json!({
            "v": 1,
            "project_id": "00000000-0000-0000-0000-000000000000",
            "source": "function",
            "scope": { "relations": [
                { "plane": "lake", "home": "lake", "schema": "app_x", "table": "orders" }
            ] }
        })
    );
    assert_eq!(
        serde_json::to_value(Scope::Project).unwrap(),
        serde_json::json!("project")
    );
}
