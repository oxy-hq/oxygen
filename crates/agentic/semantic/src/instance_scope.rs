//! The one instance-scope rule the metric-tree surfaces share: an instance's
//! `(entity, key)` as airlayer `QueryFilter`s.
//!
//! Down from `oxy-workspace-runtime`'s `metric_tree_exec` in domain S3-2, so
//! `oxy-api-metric-monitoring` reads it without naming the workspace runtime;
//! the runtime re-exports it at its old path. Pure over the semantic layer.

/// The rule, once, for both surfaces.
///
/// The `projects/` twin needs the same decision in a different error currency
/// (a `Response`, not a `MetricTreeError`), so the rule lives here and each
/// caller supplies only the wrapping. Two copies of *this* is what a scope that
/// silently drops on one surface and errors on the other would look like.
///
/// Returns the message on failure rather than an error type, so neither
/// currency leaks into the other's module.
///
/// `instance` is the request's `(entity, key)`: the metric-monitoring
/// `BaselineInstance` spelled in plain strings, so this rule needs nothing from
/// that domain (depth E9c). Its signature is the projection's `ScopeFn`, which
/// both projection surfaces pass this function as.
pub fn baseline_scope_core(
    layer: &oxy_airlayer_compat::SemanticLayer,
    instance: Option<(&str, &str)>,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, String> {
    let Some((entity, key)) = instance else {
        return Ok(Vec::new());
    };
    instance_scope_filters(layer, entity, key).ok_or_else(|| {
        format!("cannot scope to '{key}': no entity named '{entity}' in the semantic layer")
    })
}

/// An instance scope as airlayer `QueryFilter`s, for callers that drive the
/// engine directly rather than through a `SemanticQueryConfig` (the metric-tree
/// ops). The one instance-scope rule: [`baseline_scope_core`] and the IDE's
/// `oxy-api-metric-monitoring` breakdowns both read it from here. It lived in
/// `oxy_world_model::graph` until depth E1, whose only use of it was these
/// metric-tree surfaces; moving it here took workspace-runtime off that domain.
///
/// Pins the entity's **own** view by primary key — `cities.city = 'Amsterdam'` —
/// and leaves the join to airlayer, exactly as the world model's per-instance
/// measure queries do. That is what makes it work for a measure declared
/// several hops away: `orders` has no `city` key of its own, but the join graph
/// resolves `orders → stores → cities`, and every hop is many-to-one so nothing
/// fans out.
///
/// Deliberately *not* the world model's `instance_filter_for_view`, which pins
/// the *target* view through a direct foreign key. That is the right rule for a
/// breakdown, which values one view at a time and can mark an unreachable view
/// unvalued. Here it would refuse every measure more than one hop from the
/// entity — which is most of what a city or region instance lists.
///
/// `key` is the instance key as the world-model API spells it: a JSON array for
/// a composite key, else a bare scalar. A single value pins the first primary
/// key column; several are zipped with the key columns in order. `None` means
/// the entity has no primary view to pin.
pub fn instance_scope_filters(
    layer: &oxy_airlayer_compat::SemanticLayer,
    entity: &str,
    key: &str,
) -> Option<Vec<oxy_airlayer_compat::engine::query::QueryFilter>> {
    use oxy_airlayer_compat::engine::query::{FilterOperator, QueryFilter};
    use oxy_airlayer_compat::schema::models::EntityType;

    let (view, primary) = layer.views.iter().find_map(|v| {
        v.entities
            .iter()
            .find(|e| e.entity_type == EntityType::Primary && e.name == entity)
            .map(|e| (v, e))
    })?;
    let pk_cols = primary.get_keys();
    let key_values: Vec<String> =
        serde_json::from_str::<Vec<String>>(key).unwrap_or_else(|_| vec![key.to_string()]);

    let eq = |col: &str, value: &str| QueryFilter {
        member: Some(format!("{}.{col}", view.name)),
        operator: Some(FilterOperator::Equals),
        values: vec![value.to_string()],
        and: None,
        or: None,
    };
    Some(if key_values.len() == 1 {
        let first = pk_cols.first().map(String::as_str).unwrap_or_default();
        vec![eq(first, &key_values[0])]
    } else {
        pk_cols
            .iter()
            .zip(&key_values)
            .map(|(c, v)| eq(c, v))
            .collect()
    })
}
