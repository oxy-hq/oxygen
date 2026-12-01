//! The adapter's error mapping, and that an unconfigured deployment reads as
//! `Disabled` for every kind (the 503 and the empty-result branches hang on it).

use super::*;

#[test]
fn every_tenant_error_maps_to_the_same_variant_and_text() {
    let disabled = tenant::AirhouseError::Disabled;
    let text = disabled.to_string();
    let mapped = error(disabled);
    assert!(matches!(mapped, AirhouseError::Disabled));
    assert_eq!(mapped.to_string(), text);

    let mapped = error(tenant::AirhouseError::Mint("m".into()));
    assert!(matches!(&mapped, AirhouseError::Mint(m) if m == "m"));
    assert_eq!(mapped.to_string(), "broker mint failed: m");

    let mapped = error(tenant::AirhouseError::Connect("c".into()));
    assert!(matches!(&mapped, AirhouseError::Connect(m) if m == "c"));
    assert_eq!(mapped.to_string(), "connect failed: c");

    let mapped = error(tenant::AirhouseError::Ddl("d".into()));
    assert!(matches!(&mapped, AirhouseError::Ddl(m) if m == "d"));
    assert_eq!(mapped.to_string(), "schema DDL failed: d");

    let mapped = error(tenant::AirhouseError::Insert("i".into()));
    assert!(matches!(&mapped, AirhouseError::Insert(m) if m == "i"));
    assert_eq!(mapped.to_string(), "INSERT failed: i");
}

#[tokio::test]
async fn an_unconfigured_deployment_is_disabled_for_every_kind() {
    // The tenant client reads its config per open, so with no `AIRHOUSE_*`
    // set nothing here reaches a network or a database.
    let configured = [
        "AIRHOUSE_BASE_URL",
        "AIRHOUSE_ADMIN_TOKEN",
        "AIRHOUSE_WIRE_HOST",
        "AIRHOUSE_WIRE_PORT",
    ]
    .iter()
    .any(|v| std::env::var(v).is_ok_and(|s| !s.is_empty()));
    if configured {
        return;
    }
    for kind in [
        SessionKind::Ingest,
        SessionKind::Reads,
        SessionKind::Retention,
        SessionKind::Schema,
    ] {
        let opened = TenantAirhouse.open(Uuid::new_v4(), kind).await;
        assert!(
            matches!(opened, Err(AirhouseError::Disabled)),
            "{kind:?} should be Disabled without AIRHOUSE_* config"
        );
    }
}
