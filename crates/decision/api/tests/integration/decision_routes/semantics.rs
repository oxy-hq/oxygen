//! The seeded decision's semantic model, compiled into its revision, and the ports that read
//! it: the production `WorkspaceSemantics`, counted. A world without [`compile_model`] has no
//! model to load, so the same ports answer an error: a scope that cannot be told.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use entity::{semantic_topics, semantic_views, workspace_compiled_configs, workspaces};
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_surface_core::decision_ports::{DecisionPorts, WorkspaceSemantics};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, DatabaseConnection, EntityTrait, IntoActiveModel,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::decision_lifecycle::seed::World;

/// The external system [`compile_model`] binds the decision's entity key to.
pub(super) const SYSTEM: &str = "toast";

/// Compile the decision's topic (`skus`, key `sku`) into `w`'s revision, the key bound to the
/// locations registry through [`SYSTEM`] when `bound`.
pub(super) async fn compile_model(db: &DatabaseConnection, w: &World, bound: bool) {
    let mut ws = workspaces::Entity::find_by_id(w.workspace)
        .one(db)
        .await
        .unwrap()
        .expect("the world's workspace")
        .into_active_model();
    // A replica's: the row names a directory this node does not hold.
    ws.path = Set(Some("/nonexistent-oxy-workspace".into()));
    ws.update(db).await.expect("give the workspace a path");
    // A compile writes both; a revision with no config is not read from at all.
    workspace_compiled_configs::ActiveModel {
        revision_id: Set(w.revision),
        databases: Set(json!([])),
        models: Set(Some(json!([]))),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed the compiled config");
    let mut sku = json!({ "name": "sku", "type": "primary", "key": "sku" });
    if bound {
        sku["binding"] = json!({ "registry": "locations", "system": SYSTEM });
    }
    semantic_views::ActiveModel {
        revision_id: Set(w.revision),
        name: Set("skus".into()),
        file_path: Set("semantics/views/skus.view.yml".into()),
        definition: Set(json!({
            "name": "skus",
            "table": "skus",
            "entities": [sku],
            "dimensions": [{ "name": "sku", "type": "string", "expr": "sku" }],
        })),
        compiled_sql_blob_key: Set(None),
    }
    .insert(db)
    .await
    .expect("seed the view");
    let topic: Value = json!({ "name": "skus", "views": ["skus"], "base_view": "skus" });
    semantic_topics::ActiveModel {
        revision_id: Set(w.revision),
        name: Set("skus".into()),
        file_path: Set("semantics/topics/skus.topic.yml".into()),
        definition: Set(topic),
        compiled_sql_blob_key: Set(None),
    }
    .insert(db)
    .await
    .expect("seed the topic");
}

/// The production semantics, counting how many times a model was asked for.
pub(super) struct Counted {
    inner: Arc<dyn WorkspaceSemantics>,
    opened: AtomicUsize,
}

impl Counted {
    /// How many times a model was asked for.
    pub(super) fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl WorkspaceSemantics for Counted {
    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.inner.system_runner(db, workspace_id).await
    }
}

/// The production ports, and the count of the models asked of them.
pub(super) fn counted_ports() -> (DecisionPorts, Arc<Counted>) {
    let ports = crate::no_runtime::ports();
    let semantics = Arc::new(Counted {
        inner: ports.semantics.clone(),
        opened: AtomicUsize::new(0),
    });
    let ports = DecisionPorts {
        semantics: semantics.clone(),
        ..ports
    };
    (ports, semantics)
}
