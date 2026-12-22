//! [`DecisionHost`]: the app-core [`DecisionModuleHost`] where V8 lives. It
//! reads a decision module from its decision build, hashes it, and opens it on
//! a [`DecisionIsolate`] for the life of a run, with the read-only `ctx` its
//! loaders read through as the workspace (`FunctionHostFactory::decision_loader`).

use oxy_surface_core::decision_seam::{
    DECISION_MODULE_PATH, DecisionCallError, DecisionHostError, DecisionModuleHost,
    DecisionModuleSession, OpenDecisionModule, OpenedModule,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

use super::{DecisionIsolate, IsolateOpts, ReadCtx};
use oxy_custom_apps::artifact_cache;
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::function_host_factory::{DecisionLoaderSpec, FunctionHostFactory};

/// Builds the host a module's loaders read through.
#[async_trait::async_trait]
pub(super) trait LoaderHosts: Send + Sync {
    async fn host_for(
        &self,
        req: &OpenDecisionModule,
    ) -> Result<Arc<dyn FunctionHost>, DecisionHostError>;
}

/// The real one: the workspace's semantic model and warehouse, read-only, as
/// the host factory builds it.
struct WorkspaceLoaderHosts(Arc<dyn FunctionHostFactory>);

#[async_trait::async_trait]
impl LoaderHosts for WorkspaceLoaderHosts {
    async fn host_for(
        &self,
        req: &OpenDecisionModule,
    ) -> Result<Arc<dyn FunctionHost>, DecisionHostError> {
        let spec = DecisionLoaderSpec {
            org_id: req.org_id,
            project_id: req.project_id,
            namespace: req.store_id,
            decision: req.decision.clone(),
        };
        self.0
            .decision_loader(spec)
            .await
            .map_err(DecisionHostError::Spawn)
    }
}

/// Opens decision modules for the decision runs `oxy-app` executes, handed in
/// by the composition root as `SurfaceSeams::decision_host`.
pub struct DecisionHost {
    loaders: Arc<dyn LoaderHosts>,
}

impl DecisionHost {
    /// `factory` builds the host a module's loaders read through, as it
    /// builds a function's.
    pub fn new(factory: Arc<dyn FunctionHostFactory>) -> Self {
        Self {
            loaders: Arc::new(WorkspaceLoaderHosts(factory)),
        }
    }

    #[cfg(test)]
    pub(super) fn with_loaders(loaders: Arc<dyn LoaderHosts>) -> Self {
        Self { loaders }
    }
}

/// The first `@oxy-hq/cli` with `oxyc decision publish`.
pub(super) const OXYC_DECISION_MIN_VERSION: &str = "0.12.0";

/// The one message for a decision module absent from its build.
pub(super) fn module_missing(req: &OpenDecisionModule) -> DecisionHostError {
    DecisionHostError::ArtifactMissing(format!(
        "decision `{}` build {} holds no module: republish it with `oxyc decision publish {}` \
         (oxyc ≥ {OXYC_DECISION_MIN_VERSION})",
        req.decision, req.build_id, req.decision
    ))
}

/// The module's bytes from the build store, and their sha256 in hex. A
/// decision build holds one artifact, [`DECISION_MODULE_PATH`].
pub(super) async fn load_artifact(
    req: &OpenDecisionModule,
) -> Result<(String, String), DecisionHostError> {
    let path = &req.module_path;
    if path != DECISION_MODULE_PATH {
        return Err(DecisionHostError::ArtifactMissing(format!(
            "{path} is not a decision module (a decision build holds {DECISION_MODULE_PATH})"
        )));
    }
    read_module(req.store_id, &req.build_id, path)
        .await?
        .ok_or_else(|| module_missing(req))
}

/// The module at `path` in a build, as UTF-8 text with its sha256 in hex, or
/// `None` when the build holds no such file. Shared with the world host.
pub(crate) async fn read_module(
    store_id: uuid::Uuid,
    build_id: &str,
    path: &str,
) -> Result<Option<(String, String)>, DecisionHostError> {
    let Some(bytes) = artifact_cache::get(store_id, build_id, path)
        .await
        .map_err(|e| DecisionHostError::Spawn(format!("the build store failed: {e}")))?
    else {
        return Ok(None);
    };
    let hash = hex::encode(Sha256::digest(&bytes));
    let js = String::from_utf8(bytes.to_vec())
        .map_err(|_| DecisionHostError::ModuleLoad(format!("{path} is not UTF-8 text")))?;
    Ok(Some((js, hash)))
}

/// Starts `js` on its own isolate thread and waits for the module's top level
/// to run. The caller's span goes with it onto the isolate thread, so a
/// loader's `ctx.log` lands under the run that opened the module. A module is
/// custom-app code: its errors carry tenant data, so the opening thread (and
/// the isolate thread it starts) runs under the custom-app hub.
pub(crate) async fn spawn_isolate(
    js: String,
    opts: IsolateOpts,
) -> Result<DecisionIsolate, DecisionHostError> {
    let span = tracing::Span::current();
    let hub = oxy_telemetry::sentry_filter::custom_app_hub();
    tokio::task::spawn_blocking(move || {
        sentry::Hub::run(hub, || span.in_scope(|| DecisionIsolate::spawn(js, opts)))
    })
    .await
    .map_err(|e| DecisionHostError::Spawn(format!("the opening thread failed: {e}")))?
}

#[async_trait::async_trait]
impl DecisionModuleHost for DecisionHost {
    async fn open(&self, req: OpenDecisionModule) -> Result<OpenedModule, DecisionHostError> {
        let (js, module_hash) = load_artifact(&req).await?;
        let reads = self.loaders.host_for(&req).await?;
        let opts = IsolateOpts {
            seed: req.seed,
            heap_mb: req.heap_mb,
            read_ctx: Some(ReadCtx::serving(reads)),
        };
        let isolate = spawn_isolate(js, opts).await?;
        Ok(OpenedModule {
            session: Box::new(IsolateSession(isolate)),
            module_hash,
        })
    }
}

/// A [`DecisionIsolate`] behind the seam.
pub(crate) struct IsolateSession(pub(crate) DecisionIsolate);

impl DecisionModuleSession for IsolateSession {
    fn call(
        &mut self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError> {
        self.0.call(export, header, data)
    }

    fn call_json(
        &mut self,
        export: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionCallError> {
        let answer = self.0.call_json(export, args.to_string())?;
        serde_json::from_str(&answer).map_err(|e| DecisionCallError::Shape {
            export: export.to_string(),
            why: format!("the answer is not JSON: {e}"),
        })
    }

    fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
        let stop = self.0.terminate_handle();
        Arc::new(move || stop.terminate())
    }
}

#[cfg(test)]
mod tests {
    use oxy_surface_core::custom_app_environment::AppEnvironment;
    use uuid::Uuid;

    use super::*;

    use super::super::ctx_tests::ReadsHost;

    /// Reads one row through the ctx: the module opened with its loaders' host.
    const MODULE: &str = "export async function initialState(ctx, entities) {\n  const r = await ctx.query('select 40');\n  return { state: { stock: entities.map(() => 40 * r.rows[0].n) } };\n}\n";

    struct Reads(Arc<ReadsHost>);

    #[async_trait::async_trait]
    impl LoaderHosts for Reads {
        async fn host_for(
            &self,
            _: &OpenDecisionModule,
        ) -> Result<Arc<dyn FunctionHost>, DecisionHostError> {
            Ok(self.0.clone())
        }
    }

    fn request(store_id: Uuid, module_path: &str) -> OpenDecisionModule {
        OpenDecisionModule {
            org_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            decision: "restock".into(),
            store_id,
            build_id: "b1".into(),
            module_path: module_path.into(),
            environment: AppEnvironment::Production,
            seed: 7,
            heap_mb: 64,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn host_opens_artifact_from_build_store_and_hashes_it() {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set before any build-store call, in a process of its own
        // (nextest runs each test in one).
        unsafe {
            std::env::remove_var(oxy_custom_apps::build_store::BUCKET_VAR);
            std::env::set_var("OXY_STATE_DIR", dir.path());
        }
        let store_id = Uuid::new_v4();
        let files = vec![(DECISION_MODULE_PATH.to_string(), MODULE.as_bytes().to_vec())];
        oxy_custom_apps::build_store::put_build(store_id, "b1", files)
            .await
            .expect("the build is stored");

        let reads = Arc::new(ReadsHost::default());
        let host = DecisionHost::with_loaders(Arc::new(Reads(reads.clone())));
        let opened = host
            .open(request(store_id, DECISION_MODULE_PATH))
            .await
            .unwrap_or_else(|e| panic!("the module opens: {e}"));
        assert_eq!(
            opened.module_hash,
            hex::encode(Sha256::digest(MODULE.as_bytes()))
        );
        let mut session = opened.session;
        let state = session
            .call_json("initialState", serde_json::json!([["A", "B"]]))
            .expect("initialState answers");
        assert_eq!(state, serde_json::json!({ "state": { "stock": [40, 40] } }));
        assert_eq!(reads.calls(), vec!["query select 40".to_string()]);

        let missing = host
            .open(request(Uuid::new_v4(), DECISION_MODULE_PATH))
            .await;
        assert!(
            matches!(missing, Err(DecisionHostError::ArtifactMissing(m)) if m
                == "decision `restock` build b1 holds no module: republish it with `oxyc decision publish restock` (oxyc ≥ 0.12.0)")
        );
        let not_decision = host.open(request(store_id, "functions/restock.js")).await;
        assert!(matches!(
            not_decision,
            Err(DecisionHostError::ArtifactMissing(_))
        ));
    }
}
