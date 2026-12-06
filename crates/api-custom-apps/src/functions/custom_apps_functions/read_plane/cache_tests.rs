use std::time::{Duration, Instant};

use bytes::Bytes;
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, ReadSet, RelationKey, Scope,
};
use uuid::Uuid;

use super::*;
use crate::custom_apps_functions::read_plane::key::body_digest;

fn key(project: u128, function: &str) -> FnCacheKey {
    FnCacheKey {
        project_id: Uuid::from_u128(project),
        app_id: Uuid::nil(),
        env: "production".into(),
        pin_scope: String::new(),
        build_id: Uuid::nil(),
        function: function.into(),
        viewer: [0; 32],
        body: body_digest(b"{}"),
    }
}

fn orders() -> RelationKey {
    RelationKey::new(Plane::Oltp, "production", Some("app_x"), Some("orders"))
}

fn entry(body: &'static [u8], reads: &[RelationKey], ttl: Duration) -> FnCacheEntry {
    let now = Instant::now();
    FnCacheEntry {
        body: Bytes::from_static(body),
        http_status: 200,
        etag: "\"e\"".into(),
        read_set: ReadSet {
            relations: reads.iter().cloned().collect(),
            ..ReadSet::default()
        },
        stored_at: now,
        expires_at: now + ttl,
    }
}

fn invalidation(project: u128, scope: Scope) -> Invalidation {
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id: Uuid::from_u128(project),
        source: "function".into(),
        scope,
    }
}

#[test]
fn a_stored_result_answers_until_it_expires() {
    let mut store = Store::new(MAX_BYTES);
    let k = key(1, "orders");
    store.insert(
        k.clone(),
        Slot::new(&k, entry(b"[1]", &[orders()], Duration::from_secs(5)), true),
    );
    let now = Instant::now();
    assert_eq!(store.hit(&k, now).expect("fresh").body.as_ref(), b"[1]");
    assert!(store.hit(&k, now + Duration::from_secs(6)).is_none());
    assert_eq!(store.size().0, 0, "an expired entry is dropped when read");
}

#[test]
fn an_etag_only_slot_is_never_a_hit() {
    let mut store = Store::new(MAX_BYTES);
    let k = key(1, "orders");
    store.insert(
        k.clone(),
        Slot::new(
            &k,
            entry(b"[1]", &[orders()], Duration::from_secs(5)),
            false,
        ),
    );
    let now = Instant::now();
    assert!(store.hit(&k, now).is_none());
    let slot = store.get(&k, now).expect("the etag is kept");
    assert_eq!(slot.entry.etag, "\"e\"");
    assert!(slot.entry.body.is_empty(), "observe keeps no result bytes");
}

#[test]
fn the_store_evicts_the_least_recently_used_to_stay_under_its_bytes() {
    let k1 = key(1, "a");
    let k2 = key(1, "b");
    let k3 = key(1, "c");
    let one = Slot::new(&k1, entry(&[0; 1000], &[], Duration::from_secs(60)), true);
    let budget = one.size * 2;
    let mut store = Store::new(budget);
    store.insert(k1.clone(), one);
    store.insert(
        k2.clone(),
        Slot::new(&k2, entry(&[0; 1000], &[], Duration::from_secs(60)), true),
    );
    let now = Instant::now();
    assert!(store.hit(&k1, now).is_some(), "k1 is now the most recent");
    store.insert(
        k3.clone(),
        Slot::new(&k3, entry(&[0; 1000], &[], Duration::from_secs(60)), true),
    );
    assert!(
        store.hit(&k2, now).is_none(),
        "the least recently used went"
    );
    assert!(store.hit(&k1, now).is_some());
    assert!(store.hit(&k3, now).is_some());
    assert!(store.size().1 as usize <= budget);
}

#[test]
fn a_slot_larger_than_the_budget_is_not_kept_and_evicts_nothing() {
    let k1 = key(1, "a");
    let small = Slot::new(&k1, entry(b"x", &[], Duration::from_secs(60)), true);
    let mut store = Store::new(small.size + 10);
    store.insert(k1.clone(), small);
    let k2 = key(1, "b");
    store.insert(
        k2.clone(),
        Slot::new(&k2, entry(&[0; 4096], &[], Duration::from_secs(60)), true),
    );
    let now = Instant::now();
    assert!(store.hit(&k1, now).is_some());
    assert!(store.hit(&k2, now).is_none());
}

#[test]
fn a_write_drops_only_the_results_that_read_what_it_wrote() {
    let mut store = Store::new(MAX_BYTES);
    let customers = RelationKey::new(Plane::Oltp, "production", Some("app_x"), Some("customers"));
    let reads_orders = key(1, "orders");
    let reads_customers = key(1, "customers");
    let other_project = key(2, "orders");
    for (k, reads) in [
        (&reads_orders, orders()),
        (&reads_customers, customers.clone()),
        (&other_project, orders()),
    ] {
        store.insert(
            k.clone(),
            Slot::new(k, entry(b"[]", &[reads], Duration::from_secs(60)), true),
        );
    }
    let dropped = store.drop_invalidated(&invalidation(1, Scope::Relations(vec![orders()])));
    assert_eq!(dropped, 1);
    let now = Instant::now();
    assert!(store.hit(&reads_orders, now).is_none());
    assert!(store.hit(&reads_customers, now).is_some());
    assert!(
        store.hit(&other_project, now).is_some(),
        "another project's results are not touched"
    );
}

#[test]
fn wildcards_project_and_lake_scopes_reach_what_they_name() {
    let lake = RelationKey::new(Plane::Lake, "lake", Some("sales"), Some("daily"));
    let read_set = |r: &[RelationKey]| ReadSet {
        relations: r.iter().cloned().collect(),
        ..ReadSet::default()
    };
    let schema_wide = RelationKey::new(Plane::Oltp, "production", Some("app_x"), None);
    let cases = [
        (
            Scope::Relations(vec![schema_wide.clone()]),
            read_set(&[orders()]),
            true,
        ),
        (
            Scope::Relations(vec![orders()]),
            read_set(&[schema_wide]),
            true,
        ),
        (
            Scope::Relations(vec![RelationKey::new(
                Plane::Oltp,
                "staging",
                Some("app_x"),
                Some("orders"),
            )]),
            read_set(&[orders()]),
            false,
        ),
        (Scope::Project, read_set(&[]), true),
        (
            Scope::Lake {
                since: 1,
                newest: 2,
                changed: None,
            },
            read_set(&[lake.clone()]),
            true,
        ),
        (
            Scope::Lake {
                since: 1,
                newest: 2,
                changed: None,
            },
            read_set(&[orders()]),
            false,
        ),
        (
            Scope::Lake {
                since: 1,
                newest: 2,
                changed: Some(vec![RelationKey::new(
                    Plane::Lake,
                    "lake",
                    Some("sales"),
                    Some("weekly"),
                )]),
            },
            read_set(&[lake.clone()]),
            false,
        ),
        (
            Scope::Lake {
                since: 1,
                newest: 2,
                changed: Some(vec![lake.clone()]),
            },
            read_set(&[lake]),
            true,
        ),
    ];
    for (scope, read_set, expected) in cases {
        assert_eq!(
            invalidates(&invalidation(1, scope.clone()), &read_set),
            expected,
            "{scope:?} against {read_set:?}"
        );
    }
}

#[test]
fn an_unknown_version_is_the_whole_project() {
    let mut i = invalidation(1, Scope::Relations(vec![]));
    i.v = INVALIDATION_VERSION + 1;
    assert!(invalidates(&i, &ReadSet::default()));
}

#[test]
fn clear_empties_everything() {
    let mut store = Store::new(MAX_BYTES);
    let k = key(1, "orders");
    store.insert(
        k.clone(),
        Slot::new(&k, entry(b"[]", &[orders()], Duration::from_secs(60)), true),
    );
    store.clear();
    assert_eq!(store.size(), (0, 0));
    assert_eq!(
        store.drop_invalidated(&invalidation(1, Scope::Project)),
        0,
        "the project index is cleared too"
    );
}
