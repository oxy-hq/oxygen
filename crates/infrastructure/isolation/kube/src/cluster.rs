//! The Kubernetes API calls: create, watch and delete a claim, find its pod.

use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::{StreamExt, TryStreamExt};
use k8s_openapi::api::core::v1::Pod;
use kube::Client;
use kube::api::{
    Api, DeleteParams, DynamicObject, ListParams, Patch, PatchParams, PostParams,
    PropagationPolicy, WatchEvent, WatchParams,
};
use kube::core::{ApiResource, GroupVersionKind};
use oxy_isolation::IsolationError;
use serde_json::Value;
use tokio::time::Instant;

use crate::claim::{
    CLAIM_GROUP, POD_NAME_ANNOTATION, SANDBOX_GROUP, VERSION, claim_ready, pod_name, sandbox_name,
    shutdown_patch,
};

/// What `wait_ready` found.
pub enum Waited {
    /// The ready claim's `spec` and `status`.
    Ready(Value),
    TimedOut,
}

#[derive(Clone)]
pub struct Cluster {
    claims: Api<DynamicObject>,
    sandboxes: Api<DynamicObject>,
    pub pods: Api<Pod>,
}

impl Cluster {
    pub fn new(client: Client, namespace: &str) -> Self {
        let claim = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk(CLAIM_GROUP, VERSION, "SandboxClaim"),
            "sandboxclaims",
        );
        let sandbox = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk(SANDBOX_GROUP, VERSION, "Sandbox"),
            "sandboxes",
        );
        Self {
            claims: Api::namespaced_with(client.clone(), namespace, &claim),
            sandboxes: Api::namespaced_with(client.clone(), namespace, &sandbox),
            pods: Api::namespaced(client, namespace),
        }
    }

    /// Create the claim; its generated name.
    pub async fn create_claim(&self, manifest: Value) -> Result<String, IsolationError> {
        let object: DynamicObject = serde_json::from_value(manifest)
            .map_err(|e| IsolationError::Backend(format!("claim manifest: {e}")))?;
        let created = self
            .claims
            .create(&PostParams::default(), &object)
            .await
            .map_err(|e| api_err(&e, "create a SandboxClaim"))?;
        created
            .metadata
            .name
            .ok_or_else(|| IsolationError::Backend("the API server named no claim".to_string()))
    }

    /// Watch the claim until its `Ready` condition is `True`, or `wait` passes.
    pub async fn wait_ready(&self, name: &str, wait: Duration) -> Result<Waited, IsolationError> {
        match tokio::time::timeout_at(Instant::now() + wait, self.watch_ready(name)).await {
            Ok(found) => found.map(Waited::Ready),
            Err(_) => Ok(Waited::TimedOut),
        }
    }

    async fn watch_ready(&self, name: &str) -> Result<Value, IsolationError> {
        let params = WatchParams::default()
            .fields(&format!("metadata.name={name}"))
            .timeout(30);
        loop {
            let mut events = self
                .claims
                .watch(&params, "0")
                .await
                .map_err(|e| api_err(&e, "watch a SandboxClaim"))?
                .boxed();
            while let Some(event) = events
                .try_next()
                .await
                .map_err(|e| api_err(&e, "watch a SandboxClaim"))?
            {
                if let Some(claim) = ready_claim(event)? {
                    return Ok(claim);
                }
            }
            // The server ended the watch at its timeout: look again.
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The pod behind a ready claim.
    pub async fn resolve_pod(&self, claim: &Value) -> Result<String, IsolationError> {
        let sandbox = sandbox_name(claim).ok_or_else(|| {
            IsolationError::Backend("the ready claim names no sandbox".to_string())
        })?;
        let object = self
            .sandboxes
            .get(sandbox)
            .await
            .map_err(|e| api_err(&e, "read a Sandbox"))?;
        let annotation = object
            .metadata
            .annotations
            .as_ref()
            .and_then(|a| a.get(POD_NAME_ANNOTATION))
            .map(String::as_str);
        Ok(pod_name(sandbox, annotation))
    }

    /// Delete the claim; a claim already gone (the TTL ran) is `Ok`.
    pub async fn delete_claim(&self, name: &str) -> Result<(), IsolationError> {
        let params = DeleteParams {
            propagation_policy: Some(PropagationPolicy::Background),
            ..DeleteParams::default()
        };
        match self.claims.delete(name, &params).await {
            Ok(_) => Ok(()),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
            Err(e) => Err(api_err(&e, "delete a SandboxClaim")),
        }
    }

    /// The claim, or `None` when there is none.
    pub async fn get_claim(&self, name: &str) -> Result<Option<DynamicObject>, IsolationError> {
        self.claims
            .get_opt(name)
            .await
            .map_err(|e| api_err(&e, "read a SandboxClaim"))
    }

    /// Move the claim's reaper to `at`. `false` when the claim is gone (404).
    /// Needs `patch` on `sandboxclaims`.
    pub async fn set_shutdown(
        &self,
        name: &str,
        at: DateTime<Utc>,
    ) -> Result<bool, IsolationError> {
        let patch = shutdown_patch(at);
        match self
            .claims
            .patch(name, &PatchParams::default(), &Patch::Merge(&patch))
            .await
        {
            Ok(_) => Ok(true),
            Err(kube::Error::Api(status)) if status.code == 404 => Ok(false),
            Err(e) => Err(api_err(&e, "patch a SandboxClaim")),
        }
    }

    /// The live claims labelled `selector` (the org's, for the cap): each
    /// one's creation time and name. A claim already being deleted is not
    /// live. Needs `list` on `sandboxclaims`.
    pub async fn live_claims(
        &self,
        selector: &str,
    ) -> Result<Vec<crate::org_cap::OrgClaim>, IsolationError> {
        let list = self
            .claims
            .list(&ListParams::default().labels(selector))
            .await
            .map_err(|e| api_err(&e, "list SandboxClaims"))?;
        Ok(list
            .items
            .into_iter()
            .filter(|c| c.metadata.deletion_timestamp.is_none())
            .filter_map(|c| {
                Some(crate::org_cap::OrgClaim {
                    created: c.metadata.creation_timestamp.map(|t| t.0.as_second()),
                    name: c.metadata.name?,
                })
            })
            .collect())
    }

    /// Whether the claim still exists.
    pub async fn claim_exists(&self, name: &str) -> Result<bool, IsolationError> {
        self.claims
            .get_opt(name)
            .await
            .map(|c| c.is_some())
            .map_err(|e| api_err(&e, "read a SandboxClaim"))
    }
}

fn ready_claim(event: WatchEvent<DynamicObject>) -> Result<Option<Value>, IsolationError> {
    match event {
        WatchEvent::Added(o) | WatchEvent::Modified(o) => {
            // `data` holds spec and status, which is all that is read later.
            Ok(claim_ready(&o.data).then_some(o.data))
        }
        WatchEvent::Deleted(_) => Err(IsolationError::Backend(
            "the claim was deleted while waiting for it".to_string(),
        )),
        WatchEvent::Error(e) => Err(IsolationError::Backend(format!(
            "watching the claim failed: {} ({})",
            e.message, e.code
        ))),
        WatchEvent::Bookmark(_) => Ok(None),
    }
}

/// An API failure as the port's error: RBAC is named, since it is the usual
/// first-deploy failure.
pub fn api_err(error: &kube::Error, doing: &str) -> IsolationError {
    match error {
        kube::Error::Api(status) if status.code == 401 || status.code == 403 => {
            IsolationError::Backend(format!(
                "cannot {doing}: the API server refused ({}); check the worker ServiceAccount's RBAC in the isolation namespace",
                status.message
            ))
        }
        other => IsolationError::Backend(format!("cannot {doing}: {other}")),
    }
}
