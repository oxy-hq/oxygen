//! The instance-scope rule's tests, moved with [`super::instance_scope_filters`]
//! from `oxy_world_model::graph::query` (depth E1).

use super::instance_scope_filters;

/// A fact view (`orders`) joined many-to-one to a dimension view (`stores`),
/// which in turn rolls up to `cities` — so `city` sits two hops from the
/// measure, the shape instance scoping must handle.
fn star_layer() -> oxy_airlayer_compat::SemanticLayer {
    let orders: oxy_airlayer_compat::View = serde_json::from_value(serde_json::json!({
        "name": "orders",
        "table": "orders",
        "entities": [
            {"name": "order", "type": "primary", "key": "order_id"},
            {"name": "retail_store", "type": "foreign", "key": "store_id"},
        ],
        "dimensions": [
            {"name": "order_id", "type": "number", "expr": "id"},
            {"name": "store_id", "type": "number", "expr": "store_id"},
        ],
    }))
    .expect("valid view");
    let stores: oxy_airlayer_compat::View = serde_json::from_value(serde_json::json!({
        "name": "stores",
        "table": "stores",
        "entities": [
            {"name": "retail_store", "type": "primary", "key": "store_id"},
            {"name": "city", "type": "foreign", "key": "city"},
        ],
        "dimensions": [
            {"name": "store_id", "type": "number", "expr": "store_id"},
            {"name": "store_name", "type": "string", "expr": "store_name"},
            {"name": "city", "type": "string", "expr": "city"},
        ],
    }))
    .expect("valid view");
    let cities: oxy_airlayer_compat::View = serde_json::from_value(serde_json::json!({
        "name": "cities",
        "table": "cities",
        "entities": [{"name": "city", "type": "primary", "key": "city"}],
        "dimensions": [{"name": "city", "type": "string", "expr": "city"}],
    }))
    .expect("valid view");
    // `customers` is unrelated — nothing joins it to `retail_store`.
    let customers: oxy_airlayer_compat::View = serde_json::from_value(serde_json::json!({
        "name": "customers",
        "table": "customers",
        "entities": [{"name": "customer", "type": "primary", "key": "customer_id"}],
        "dimensions": [{"name": "customer_id", "type": "number", "expr": "id"}],
    }))
    .expect("valid view");
    oxy_airlayer_compat::SemanticLayer::new(vec![orders, stores, cities, customers], None)
}

#[test]
fn instance_scope_filters_pin_the_entity_own_view_by_pk() {
    let f = instance_scope_filters(&star_layer(), "retail_store", "7")
        .expect("retail_store has a primary view");
    assert_eq!(f.len(), 1);
    // Pin the entity's own view and let airlayer resolve the join from
    // whatever view the measure lives on — the same shape the per-instance
    // measure queries use. Pinning the *target* view through a direct FK
    // instead would refuse any measure more than one hop out.
    assert_eq!(f[0].member.as_deref(), Some("stores.store_id"));
    assert_eq!(f[0].values, vec!["7".to_string()]);
}

#[test]
fn instance_scope_filters_pin_an_entity_several_hops_from_the_measure() {
    // Regression: a `city` instance sizing a measure declared on `orders`.
    // `orders` has no `city` key — the path is orders → stores → cities — so
    // an FK-on-the-target-view rule refuses it, 500ing every city panel.
    let f = instance_scope_filters(&star_layer(), "city", "Amsterdam")
        .expect("city has a primary view");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].member.as_deref(), Some("cities.city"));
    assert_eq!(f[0].values, vec!["Amsterdam".to_string()]);
}

#[test]
fn instance_scope_filters_refuse_an_unknown_entity() {
    // Nothing to pin — the caller must refuse rather than silently scan the
    // population under an instance header.
    assert!(instance_scope_filters(&star_layer(), "not_an_entity", "7").is_none());
}

#[test]
fn instance_scope_filters_zip_a_composite_key_with_its_columns() {
    // A JSON-array key pins every primary-key column, in declaration order.
    let lines: oxy_airlayer_compat::View = serde_json::from_value(serde_json::json!({
        "name": "order_lines",
        "table": "order_lines",
        "entities": [
            {"name": "order_line", "type": "primary", "keys": ["order_id", "line_no"]},
        ],
        "dimensions": [
            {"name": "order_id", "type": "number", "expr": "order_id"},
            {"name": "line_no", "type": "number", "expr": "line_no"},
        ],
    }))
    .expect("valid view");
    let layer = oxy_airlayer_compat::SemanticLayer::new(vec![lines], None);
    let f = instance_scope_filters(&layer, "order_line", r#"["42","3"]"#)
        .expect("order_line has a primary view");
    let members: Vec<_> = f.iter().map(|q| q.member.as_deref()).collect();
    assert_eq!(
        members,
        vec![Some("order_lines.order_id"), Some("order_lines.line_no")]
    );
    assert_eq!(f[0].values, vec!["42".to_string()]);
    assert_eq!(f[1].values, vec!["3".to_string()]);
}
