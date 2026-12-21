//! `ctx.llm.complete` naming a stored object by a key the storage plane
//! refuses, through the real host: a short key and another app's silo each
//! answer `LlmBadRequest: storage access denied: ...`, the
//! label an app matches on, and not storage's own unlabelled sentence. The
//! refusal comes before any bucket is asked, so none is configured here.

use oxy_custom_apps_host::host::{FunctionCapabilities, ProjectFunctionHost, into_arc};
use oxy_custom_apps_runtime::function_ctx::InvocationIdentity;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_surface_core::operating_graph::reach::Reach;
use sea_orm::EntityTrait;
use serde_json::json;
use uuid::Uuid;

use crate::app_environments::seed_app;
use crate::common::{Schema, fresh_db};
use crate::staging_homes_fixture::{duck, production, workspace};

async fn refusal(key: &str, storage_read: bool) -> String {
    let db = fresh_db(Schema::All).await.0;
    let app = entity::apps::Entity::find_by_id(seed_app(&db).await)
        .one(&db)
        .await
        .expect("read app")
        .expect("the app");
    let ws = workspace(&duck("w")).await;
    let host = into_arc(ProjectFunctionHost::new(
        ws.ctx(),
        crate::query_executor(),
        (db.clone(), crate::host_ports()),
        Vec::new(),
        app.project_id,
        app.id,
        app.org_id,
        Uuid::nil(),
        app.name.clone(),
        FunctionCapabilities {
            llm: true,
            storage_read,
            ..Default::default()
        },
        Default::default(),
        Reach::nowhere(),
        InvocationIdentity {
            invocation_id: Uuid::new_v4(),
            function_name: "read-bill".into(),
            mode: "route".into(),
            request_id: None,
            app_slug: app.slug.clone(),
            user_id: None,
            user_email: None,
            credential_token_id: None,
        },
        production(&[]),
    ));
    host.llm_complete(json!({
        "content": [
            { "type": "document", "storageKey": key },
            { "type": "text", "text": "What is the total?" },
        ],
    }))
    .await
    .expect_err("a refused key is an error")
    .to_string()
}

#[tokio::test]
async fn a_short_key_and_another_apps_key_are_the_functions_bad_request() {
    let other = format!("customer-app-storage/{}/a.pdf", Uuid::new_v4());
    for key in ["invoices/a.pdf", other.as_str()] {
        let seen = refusal(key, true).await;
        assert!(
            seen.starts_with("LlmBadRequest: storage access denied: key '"),
            "{key}: {seen}"
        );
        assert!(
            seen.contains("is outside this app's storage"),
            "{key}: {seen}"
        );
    }
}

/// Without `storage.read` the capability refusal still comes first, in
/// `ctx.storage.get`'s words and unlabelled.
#[tokio::test]
async fn the_capability_refusal_is_untouched() {
    let seen = refusal("invoices/a.pdf", false).await;
    assert!(seen.starts_with("StorageCapabilityMissing"), "{seen}");
}
