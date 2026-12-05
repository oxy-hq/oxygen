//! The project context is the one production host that serves rollups, so it
//! is the one that must hand the compile its manifest port (domain R6 part 2).
//! `SemanticWorkspace::rollup_manifests` defaults to `None`, and a `None`
//! there turns rollups off with every query still answered by the warehouse:
//! nothing else would fail if this override were dropped.

use std::sync::{Arc, RwLock};

use oxy_airlayer_compat::query::SemanticWorkspace;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;

use crate::test_support::host;

async fn manager() -> oxy_config_loader::adapters::workspace::manager::WorkspaceManager<
    oxy_config_loader::config::WorkingCopy,
> {
    let dir = tempfile::tempdir().expect("tempdir");
    oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder::new(uuid::Uuid::from_u128(
        1239,
    ))
    .with_working_copy(
        &dir.path().join("absent"),
        None,
        oxy_config_loader::config::OnMissing::Empty,
    )
    .await
    .expect("a manager builds from the database column, unstat-ed")
    .build()
    .await
    .expect("workspace manager")
}

#[tokio::test]
async fn a_project_context_with_a_cache_has_a_rollup_tier() {
    let ctx = super::OxyProjectContext::new(manager().await, &host());
    assert!(
        SemanticWorkspace::rollup_manifests(&ctx).is_some(),
        "the project context must hand the compile its state-dir manifest port"
    );
    assert!(
        SemanticWorkspace::preagg_context(&ctx).is_none(),
        "no refresh-key cache, no rollup tier"
    );

    let ctx = ctx.with_preagg_cache(Arc::new(RwLock::new(RefreshKeyCache::new())));
    let preagg = SemanticWorkspace::preagg_context(&ctx)
        .expect("a cache and a manifest port make a rollup tier");
    assert_eq!(preagg.workspace_id, uuid::Uuid::from_u128(1239));
}
