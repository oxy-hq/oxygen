//! Unit tests for `frontline_device_proof.rs`: the four key columns are one
//! fact. No CHECK holds them together yet (the migration that added them says
//! why), so these pin the two places the code does: the bind writes all four or
//! none, and the mint reads anything less than all four as no key.

use super::*;
use sea_orm::QueryTrait;
use sea_orm::sea_query::PostgresQueryBuilder;

const KEY_COLUMNS: [&str; 4] = ["public_key", "key_id", "key_alg", "key_bound_at"];

fn bind_sql(key: Option<&DevicePublicKey>) -> String {
    bind_update(
        Uuid::nil(),
        sea_orm::Condition::all(),
        "h".repeat(64),
        key,
        Utc::now(),
    )
    .as_query()
    .to_string(PostgresQueryBuilder)
}

fn device(key: bool) -> devices::Model {
    let now = Utc::now();
    devices::Model {
        id: Uuid::nil(),
        org_id: Uuid::nil(),
        name: "till".into(),
        return_to: None,
        enrol_token_hash: None,
        enrol_expires_at: None,
        secret_hash: Some("h".repeat(64)),
        created_by: None,
        created_at: now.into(),
        bound_at: Some(now.into()),
        last_seen_at: None,
        revoked_at: None,
        location_id: None,
        idle_timeout_seconds: None,
        public_key: key.then(|| "spki".to_string()),
        key_id: key.then(|| "kid".to_string()),
        key_alg: key.then(|| ALG.to_string()),
        key_bound_at: key.then(|| now.into()),
    }
}

#[test]
fn a_bind_without_a_key_clears_all_four_columns() {
    let sql = bind_sql(None);
    for col in KEY_COLUMNS {
        assert!(
            sql.contains(&format!("\"{col}\" = NULL")),
            "{col} not cleared: {sql}"
        );
    }
}

#[test]
fn a_bind_with_a_key_sets_all_four_columns() {
    let key = DevicePublicKey {
        spki_b64: "spki".into(),
        key_id: "kid".into(),
    };
    let sql = bind_sql(Some(&key));
    assert!(sql.contains("\"public_key\" = 'spki'"), "{sql}");
    assert!(sql.contains("\"key_id\" = 'kid'"), "{sql}");
    assert!(sql.contains(&format!("\"key_alg\" = '{ALG}'")), "{sql}");
    assert!(sql.contains("\"key_bound_at\" = '"), "{sql}");
    for col in KEY_COLUMNS {
        assert!(!sql.contains(&format!("\"{col}\" = NULL")), "{col}: {sql}");
    }
}

#[test]
fn only_a_whole_key_is_an_enrolled_key() {
    assert_eq!(enrolled_key(&device(true)), Some("spki"));
    assert_eq!(enrolled_key(&device(false)), None);

    let partials: [fn(&mut devices::Model); 4] = [
        |r| r.public_key = None,
        |r| r.key_id = None,
        |r| r.key_alg = None,
        |r| r.key_bound_at = None,
    ];
    for (i, clear) in partials.into_iter().enumerate() {
        let mut row = device(true);
        clear(&mut row);
        assert_eq!(enrolled_key(&row), None, "{} cleared", KEY_COLUMNS[i]);
    }

    let mut other_alg = device(true);
    other_alg.key_alg = Some("RS256".into());
    assert_eq!(enrolled_key(&other_alg), None);
}
