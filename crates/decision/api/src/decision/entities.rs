//! Which entities a run simulates: the distinct `key` values of `entities.topic` under
//! `entities.filter`, sorted, read through the semantic layer.

use async_trait::async_trait;
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_decision::entities::qualify;
use oxy_decision::spec::EntitiesSpec;
use sea_orm::DatabaseConnection;
use serde_json::json;
use uuid::Uuid;

#[async_trait]
pub trait EntityLister: Send + Sync {
    /// The entity keys, distinct and sorted. Empty is an answer (the run refuses it with
    /// `DecisionError::NoEntities`), not an error.
    async fn list(
        &self,
        workspace_id: Uuid,
        revision_id: Uuid,
        entities: &EntitiesSpec,
    ) -> Result<Vec<String>, String>;

    /// The semantic member `entities.key` names: `key` [`qualify`]d against the topic's
    /// view (`view.dim`), the name a world's `grain.entity` gives the same dimension. A run
    /// that records its forecasts names its entities by it. No default: a bare key would
    /// route nowhere.
    async fn key_member(
        &self,
        workspace_id: Uuid,
        revision_id: Uuid,
        entities: &EntitiesSpec,
    ) -> Result<String, String>;
}

/// The production lister: the workspace's system-mode metric-tree runner (the query path
/// `OxyMetricTreeRunner` serves explain and reconciliation with), over the promoted
/// revision's semantic model (`build_workspace_ctx`), never a working copy.
///
/// **[format]** `topic` names a semantic topic; its `base_view` (else its first view) owns
/// `key` (a bare dimension name, or `view.dim`). `filter` names a segment of that view (or
/// `view.segment`). One grouped query by the key over the view's injected row-count measure.
pub struct SemanticEntityLister {
    pub db: DatabaseConnection,
    pub ports: oxy_surface_core::decision_ports::DecisionPorts,
}

/// The row-count measure `oxy-airlayer-compat` injects into every view.
pub(crate) const ROW_COUNT: &str = "__oxy_row_count";

/// The grouped query and its key member for `entities` over `view`.
pub fn entity_query(view: &str, entities: &EntitiesSpec) -> Result<(QueryRequest, String), String> {
    let key = qualify(view, &entities.key);
    let segments: Vec<String> = (entities.filter.iter()).map(|f| qualify(view, f)).collect();
    // NULL keys are excluded in SQL, so every key the runner hands back is a real one, even
    // one that reads "null" (the runner writes a NULL cell as that string).
    let request = json!({
        "measures": [format!("{view}.{ROW_COUNT}")],
        "dimensions": [key],
        "filters": [{ "member": key, "operator": "set" }],
        "segments": segments,
        "limit": oxy_airlayer_compat::engine::UNBOUNDED_QUERY_LIMIT,
    });
    let request = serde_json::from_value(request).map_err(|e| e.to_string())?;
    Ok((request, key))
}

/// The distinct keys, sorted. NULL keys never reach here ([`entity_query`] filters them).
pub fn distinct_sorted(rows: Vec<(Vec<String>, f64)>) -> Vec<String> {
    let mut keys: Vec<String> = (rows.into_iter())
        .filter_map(|(mut k, _)| k.pop())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// The semantic model the lister reads: the workspace's system-mode metric-tree runner over
/// the promoted revision.
pub async fn load_layer(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    ports: &oxy_surface_core::decision_ports::DecisionPorts,
) -> Result<oxy_airlayer_compat::SemanticLayer, String> {
    let runner = ports.semantics.system_runner(db, workspace_id).await?;
    runner
        .load_layer()
        .await
        .map_err(|e| format!("loading the semantic model: {e}"))
}

/// The view that owns `entities.key`: the topic's `base_view`, else its first view.
pub fn topic_view(
    layer: &oxy_airlayer_compat::SemanticLayer,
    entities: &EntitiesSpec,
) -> Result<String, String> {
    let topic = (layer.topics.iter().flatten())
        .find(|t| t.name == entities.topic)
        .ok_or_else(|| {
            format!(
                "entities.topic `{}` is not a semantic topic",
                entities.topic
            )
        })?;
    (topic.base_view.clone())
        .or_else(|| topic.views.first().cloned())
        .ok_or_else(|| format!("topic `{}` has no views", entities.topic))
}

#[async_trait]
impl EntityLister for SemanticEntityLister {
    async fn list(
        &self,
        workspace_id: Uuid,
        _revision_id: Uuid,
        entities: &EntitiesSpec,
    ) -> Result<Vec<String>, String> {
        let runner = (self.ports.semantics)
            .system_runner(&self.db, workspace_id)
            .await?;
        let layer = runner
            .load_layer()
            .await
            .map_err(|e| format!("loading the semantic model: {e}"))?;
        let view = topic_view(&layer, entities)?;
        let (request, key) = entity_query(&view, entities)?;
        let rows = runner
            .run_query_grouped(request, vec![key])
            .await
            .map_err(|e| format!("listing entities: {e}"))?;
        Ok(distinct_sorted(rows))
    }

    /// A key already `view.dim` is its own member, with no model read.
    async fn key_member(
        &self,
        workspace_id: Uuid,
        _revision_id: Uuid,
        entities: &EntitiesSpec,
    ) -> Result<String, String> {
        if entities.key.contains('.') {
            return Ok(entities.key.clone());
        }
        let layer = load_layer(&self.db, workspace_id, &self.ports).await?;
        let view = topic_view(&layer, entities)?;
        Ok(qualify(&view, &entities.key))
    }
}
